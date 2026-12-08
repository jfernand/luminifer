use luminifer::{Event, Receiver, Rejection, Sender, SenderConfig, TransferError};

/// Deterministic incompressible bytes (xorshift32).
fn noise(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn sender(session_id: u16, body: &[u8], frame_bytes: usize) -> Sender {
    Sender::from_file(
        "f.bin",
        "application/octet-stream",
        body,
        SenderConfig {
            frame_bytes,
            session_id,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn dot_style_transfer_over_loss() {
    // DOT's conformance scenario, on the luminifer wire: 300 KB of noise,
    // 2953-byte frames, deterministic ~15% loss.
    let source = noise(300_000, 0x5eed);
    let s = sender(0xbeef, &source, 2953);
    let dropped = |seq: u32| seq.wrapping_mul(2_654_435_761) % 100 < 15;
    let mut rx = Receiver::default();
    let mut fed = 0;
    for seq in 0.. {
        let f = s.frame(seq);
        assert_eq!(f.len(), 2953);
        if dropped(seq) {
            continue;
        }
        fed += 1;
        if let Event::Completed(r) = rx.receive(&f) {
            assert_eq!(r.file.bytes, source);
            assert!(
                fed <= s.total_symbols() + 2,
                "fed {fed}, Kt {}",
                s.total_symbols()
            );
            return;
        }
    }
}

#[test]
fn restart_and_finished_streams() {
    let body = noise(20_000, 1);
    let (a, b) = (sender(1, &body, 500), sender(2, &body, 500));
    let mut rx = Receiver::default();
    assert!(matches!(
        rx.receive(&a.frame(0)),
        Event::Accepted {
            new_stream: true,
            ..
        }
    ));
    assert!(matches!(
        rx.receive(&b.frame(0)),
        Event::Accepted {
            new_stream: true,
            ..
        }
    ));
    let done = (1..)
        .find_map(|seq| match rx.receive(&b.frame(seq)) {
            Event::Completed(r) => Some(r),
            _ => None,
        })
        .unwrap();
    assert_eq!(done.file.bytes, body);
    assert_eq!(rx.receive(&b.frame(3)), Event::StreamFinished);
    assert!(matches!(
        rx.receive(&a.frame(9)),
        Event::Accepted {
            new_stream: true,
            ..
        }
    ));
}

#[test]
fn ignorable_flags_and_rejections() {
    let s = sender(3, &noise(5000, 2), 500);
    let mut rx = Receiver::default();
    rx.receive(&s.frame(0));
    let mut f = s.frame(1);
    f[3] |= 0x40;
    assert!(matches!(
        rx.receive(&f),
        Event::Accepted {
            new_stream: false,
            ..
        }
    ));
    let lt = decimen::Sender::from_file("x", "", b"abc", Default::default()).unwrap();
    assert_eq!(
        rx.receive(&lt.frame(0)),
        Event::Rejected(Rejection::DecimenStream)
    );
    assert_eq!(
        rx.receive(b"https://example.com"),
        Event::Rejected(Rejection::Foreign)
    );
}

#[test]
fn corruption_is_caught() {
    let s = sender(4, &noise(8000, 3), 500);
    let mut rx = Receiver::default();
    for seq in 0.. {
        let mut f = s.frame(seq);
        if seq == 1 {
            f[30] ^= 1;
        }
        match rx.receive(&f) {
            Event::Failed { error, .. } => {
                assert_eq!(error, TransferError::ChecksumMismatch);
                return;
            }
            Event::Completed(_) => panic!("corruption went unnoticed"),
            _ => {}
        }
    }
}

#[test]
fn snippets_ride_deflated() {
    let s = Sender::from_snippet(&"over light ✓\n".repeat(500), SenderConfig::default()).unwrap();
    let mut rx = Receiver::default();
    let r = s
        .frames(0)
        .find_map(|f| match rx.receive(&f) {
            Event::Completed(r) => Some(r),
            _ => None,
        })
        .unwrap();
    assert!(r.file.deflated);
    assert_eq!(r.file.snippet_text().unwrap(), "over light ✓\n".repeat(500));
}

#[test]
fn version_1_frames_are_named_as_older() {
    let mut f = sender(5, &noise(2000, 4), 500).frame(0);
    f[2] = 1;
    let mut rx = Receiver::default();
    let Event::Rejected(r) = rx.receive(&f) else {
        panic!("a v1 frame was accepted")
    };
    assert_eq!(r, Rejection::OlderSender { version: 1 });
    assert!(r.message().unwrap().contains("older"));
}
