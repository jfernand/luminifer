//! Cross-implementation conformance against the upstream TypeScript reference.
//!
//! `fixtures/*.frames` were produced by upstream's `shared/protocol.ts` +
//! `shared/fountain.ts` (gzip by the browser-standard `CompressionStream`), as
//! a u32 LE frame count followed by u16 LE length-prefixed frames, already
//! thinned by a deterministic loss pattern.

use decimen::hash::{SplitMix32, fnv1a};
use decimen::{Compression, Event, Receiver, Sender, SenderConfig};

fn frames(bytes: &[u8]) -> Vec<&[u8]> {
    let n = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    let mut out = Vec::with_capacity(n);
    let mut pos = 4;
    for _ in 0..n {
        let len = usize::from(u16::from_le_bytes([bytes[pos], bytes[pos + 1]]));
        out.push(&bytes[pos + 2..pos + 2 + len]);
        pos += 2 + len;
    }
    assert_eq!(pos, bytes.len());
    out
}

fn receive_all(frames: &[&[u8]]) -> decimen::ReceivedFile {
    let mut rx = Receiver::default();
    for (i, f) in frames.iter().enumerate() {
        match rx.receive(f) {
            Event::Completed(r) => {
                assert_eq!(i, frames.len() - 1, "completed early");
                return r;
            }
            Event::Accepted { .. } => {}
            other => panic!("frame {i}: {other:?}"),
        }
    }
    panic!("never completed");
}

#[test]
fn decodes_typescript_gzip_stream_with_loss() {
    let r = receive_all(&frames(include_bytes!("fixtures/ts-text-gzip.frames")));
    let expected: String = (0..2000)
        .map(|i| format!("line {i}: decimen optical transfer\n"))
        .collect();
    assert_eq!(r.file.name, "notes.txt");
    assert_eq!(r.file.media_type, "text/plain");
    assert_eq!(r.file.compression, Compression::Gzip);
    assert_eq!(r.file.bytes, expected.as_bytes());
}

#[test]
fn decodes_typescript_snippet() {
    let r = receive_all(&frames(include_bytes!("fixtures/ts-snippet.frames")));
    assert_eq!(r.file.snippet_text(), Some("héllo snippet ✓ — over light"));
}

fn upstream_noise() -> Vec<u8> {
    let mut rnd = SplitMix32::new(0x5eed);
    (0..300_000).map(|_| rnd.next() as u8).collect()
}

/// Upstream's `tests/transfer.test.ts`: 300 KB of incompressible data through
/// container → fountain → wire → back over a deterministic ~15% loss.
#[test]
fn upstream_transfer_conformance() {
    let source = upstream_noise();
    let config = SenderConfig {
        frame_bytes: 2953,
        session_id: 0xbeef,
        flags: 0,
    };
    let sender =
        Sender::from_file("payload.bin", "application/octet-stream", &source, config).unwrap();
    assert!(sender.k() > 100);

    // Byte-identical to the TS sender's first 400 frames (recorded from upstream).
    let mut wire = Vec::new();
    for seq in 0..400 {
        wire.extend(sender.frame(seq));
    }
    assert_eq!(
        fnv1a(&wire),
        0x6539_2713,
        "sender output diverged from the TypeScript reference"
    );

    let dropped = |seq: u32| seq.wrapping_mul(2_654_435_761) % 100 < 15;
    let mut rx = Receiver::default();
    let mut fed = 0u32;
    for seq in 0.. {
        assert!(seq < 10_000);
        let f = sender.frame(seq);
        assert_eq!(f.len(), 2953);
        if dropped(seq) {
            continue;
        }
        fed += 1;
        match rx.receive(&f) {
            Event::Completed(r) => {
                assert_eq!(r.file.name, "payload.bin");
                assert_eq!(r.file.bytes, source);
                assert!(f64::from(fed) / f64::from(sender.k()) < 1.3);
                return;
            }
            Event::Accepted { .. } => {}
            other => panic!("{other:?}"),
        }
    }
}
