//! File → codec → QR images → rqrr → codec → file, entirely through pixels.
//! Both codecs, so only with the `decimen` feature.
#![cfg(feature = "decimen")]

use decimen::hash::SplitMix32;
use optic::{GrayImage, Layout, Mask, MaskPattern, QrConfig, Scanner, Transmitter, Version};

fn noise(n: usize, seed: u32) -> Vec<u8> {
    let mut r = SplitMix32::new(seed);
    (0..n).map(|_| r.next() as u8).collect()
}

fn run<S: optic::FrameSource>(
    tx: &mut Transmitter<S>,
    mut keep: impl FnMut(u32) -> bool,
    mut degrade: impl FnMut(GrayImage) -> GrayImage,
) -> (optic::File, u32) {
    let mut rx = Scanner::new();
    for tick in 0..2000 {
        if !keep(tick) {
            continue;
        }
        let img = degrade(tx.image(tick).unwrap());
        for e in rx.scan_image(&img) {
            assert_eq!(e.message(), None, "{e:?}");
            if let Some(f) = e.file() {
                return (f.clone(), tick);
            }
        }
    }
    panic!("never completed");
}

#[test]
fn decimen_at_version_40() {
    let body = noise(60_000, 1);
    let s = decimen::Sender::from_file(
        "a.bin",
        "",
        &body,
        decimen::SenderConfig {
            session_id: 7,
            ..Default::default()
        },
    )
    .unwrap();
    let mut tx = Transmitter::new(s, QrConfig::default(), Layout::default(), 1).unwrap();
    assert_eq!(tx.version(), Version::Normal(40));
    let (file, tick) = run(&mut tx, |_| true, |i| i);
    assert_eq!(file.bytes, body);
    assert_eq!(
        tick + 1,
        u32::from(tx.source().k()),
        "a clean sweep completes in exactly k images"
    );
}

#[test]
fn luminifer_grid_of_four_with_dropped_images() {
    let body = noise(40_000, 2);
    let config = luminifer::SenderConfig {
        frame_bytes: 1465,
        session_id: 9,
        ..Default::default()
    };
    let s = luminifer::Sender::from_file("b.bin", "", &body, config).unwrap();
    let layout = Layout {
        columns: 2,
        ..Layout::default()
    };
    let mut tx = Transmitter::new(s, QrConfig::default(), layout, 4).unwrap();
    let (file, _) = run(&mut tx, |tick| tick % 3 != 1, |i| i);
    assert_eq!(file.bytes, body);
}

/// A rough camera: downscale by 3/4 with box filtering (blur), squeeze the
/// contrast into 40..200, and add up to 12 levels of noise. rqrr loses the
/// finder patterns at 3 px per module once noise reaches about 30 levels on
/// top of the same blur and contrast.
fn camera(img: GrayImage) -> GrayImage {
    let (w, h) = (img.width * 3 / 4, img.height * 3 / 4);
    let mut out = GrayImage::white(w, h);
    let mut r = SplitMix32::new(99);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = (x * 4 / 3, y * 4 / 3);
            let mut acc = 0u32;
            for dy in 0..2 {
                for dx in 0..2 {
                    acc += u32::from(
                        img.get((sx + dx).min(img.width - 1), (sy + dy).min(img.height - 1)),
                    );
                }
            }
            let v = 40 + (acc / 4) * 160 / 255 + r.next() % 12;
            out.pixels[y * w + x] = v.min(255) as u8;
        }
    }
    out
}

#[test]
fn survives_a_degraded_capture() {
    let body = noise(8_000, 3);
    let config = decimen::SenderConfig {
        frame_bytes: 1000,
        session_id: 4,
        flags: 0,
    };
    let s = decimen::Sender::from_file("c.bin", "", &body, config).unwrap();
    let mut tx = Transmitter::new(s, QrConfig::default(), Layout::default(), 1).unwrap();
    let (file, _) = run(&mut tx, |_| true, camera);
    assert_eq!(file.bytes, body);
}

#[test]
fn best_mask_and_binary_that_looks_like_kanji() {
    // 0x93 0xe5 etc. are valid Shift JIS pairs; byte mode must carry them verbatim.
    let body: Vec<u8> = (0..3000).map(|i| [0x93, 0xe5, 0x88, 0x9f][i % 4]).collect();
    let s = luminifer::Sender::from_file(
        "d.bin",
        "application/octet-stream",
        &body,
        luminifer::SenderConfig {
            frame_bytes: 600,
            session_id: 5,
            ..Default::default()
        },
    )
    .unwrap();
    let mut tx = Transmitter::new(
        s,
        QrConfig {
            mask: Mask::Best,
            ..Default::default()
        },
        Layout::default(),
        1,
    )
    .unwrap();
    assert_eq!(run(&mut tx, |_| true, |i| i).0.bytes, body);
}

#[test]
fn mixed_codecs_and_foreign_codes_in_one_scanner() {
    let d = decimen::Sender::from_snippet(
        "from decimen",
        decimen::SenderConfig {
            frame_bytes: 300,
            session_id: 1,
            flags: 0,
        },
    )
    .unwrap();
    let l = luminifer::Sender::from_snippet(
        "from luminifer",
        luminifer::SenderConfig {
            frame_bytes: 300,
            session_id: 1,
            ..Default::default()
        },
    )
    .unwrap();
    let mut td = Transmitter::new(d, QrConfig::default(), Layout::default(), 1).unwrap();
    let mut tl = Transmitter::new(l, QrConfig::default(), Layout::default(), 1).unwrap();
    let foreign = optic::render(
        &[optic::Symbol::encode(
            b"https://example.com/",
            Version::Normal(2),
            &QrConfig {
                mask: Mask::Pinned(MaskPattern::Diamonds),
                ..Default::default()
            },
        )
        .unwrap()],
        &Layout::default(),
    );

    let mut rx = Scanner::new();
    let mut got = Vec::new();
    for tick in 0..4 {
        for img in [
            td.image(tick).unwrap(),
            foreign.clone(),
            tl.image(tick).unwrap(),
        ] {
            for e in rx.scan_image(&img) {
                assert_eq!(e.message(), None, "foreign codes must stay silent");
                if let Some(f) = e.file() {
                    got.push(f.snippet_text().unwrap().to_string());
                }
            }
        }
    }
    got.sort();
    assert_eq!(got, ["from decimen", "from luminifer"]);
}

#[test]
fn every_code_in_a_2x2_version_40_grid_decodes() {
    // Regression: rqrr alone misgroups finder patterns across neighbouring codes
    // and misses one code of tick 7 with this payload; the crop rescan finds it.
    let s = decimen::Sender::from_file(
        "e.bin",
        "",
        noise(50_000, 5),
        decimen::SenderConfig {
            session_id: 0x1b5c,
            ..Default::default()
        },
    )
    .unwrap();
    let mut tx = Transmitter::new(
        s,
        QrConfig::default(),
        Layout {
            columns: 2,
            ..Layout::default()
        },
        4,
    )
    .unwrap();
    for tick in 0..18 {
        assert_eq!(
            optic::scan_image(&tx.image(tick).unwrap()).len(),
            4,
            "tick {tick}"
        );
    }
}

#[test]
fn the_completing_frame_counts_in_progress() {
    let s = luminifer::Sender::from_file(
        "p.bin",
        "",
        noise(3000, 6),
        luminifer::SenderConfig {
            frame_bytes: 300,
            session_id: 2,
            ..Default::default()
        },
    )
    .unwrap();
    let need = u64::from(s.total_symbols());
    let mut rx = Scanner::new();
    let last = (0..)
        .map(|seq| rx.receive(&s.frame(seq)))
        .find(|e| e.file().is_some())
        .unwrap();
    assert_eq!(last.progress(), Some((need, need)));
}
