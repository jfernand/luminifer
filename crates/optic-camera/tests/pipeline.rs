//! The pipeline against a simulated camera: a 10 fps QR movie filmed at 30 fps,
//! the code at 3.5 px per module inside a 1280x720 frame, with blur and noise.

use std::io;
use std::ops::ControlFlow;
use std::time::Duration;

use decimen::hash::SplitMix32;
use optic::{AnySender, CodecChoice, GrayImage, Layout, QrConfig, Scanner, Transmitter};
use optic_camera::{Capture, Options, Outcome, run};

struct FakeCamera {
    tx: Transmitter<AnySender>,
    shot: u32,
    rnd: SplitMix32,
}

impl Capture for FakeCamera {
    fn next_frame(&mut self) -> io::Result<Option<GrayImage>> {
        let tick = self.shot / 3; // each movie frame is seen by three captures
        self.shot += 1;
        let code = self.tx.image(tick).unwrap();
        let (w, h) = (1280usize, 720usize);
        let mut frame = GrayImage {
            width: w,
            height: h,
            pixels: vec![90; w * h],
        };
        // Resample the 4 px/module code to 3.5 px/module by area averaging,
        // which blurs like a lens and sensor do, at a sub-pixel offset; place
        // it off-centre; add sensor noise.
        let scale = 0.875;
        let (cw, ch) = (
            (code.width as f64 * scale) as usize,
            (code.height as f64 * scale) as usize,
        );
        let (ox, oy) = (300, 60);
        for y in 0..ch {
            for x in 0..cw {
                let (fx, fy) = ((x as f64 + 0.3) / scale, (y as f64 + 0.6) / scale);
                let (mut acc, mut n) = (0.0, 0.0);
                for j in 0..6 {
                    for i in 0..6 {
                        let sx = (fx + i as f64 / (6.0 * scale)) as usize;
                        let sy = (fy + j as f64 / (6.0 * scale)) as usize;
                        acc += f64::from(code.get(sx.min(code.width - 1), sy.min(code.height - 1)));
                        n += 1.0;
                    }
                }
                let v = 30.0 + acc / n * 190.0 / 255.0 + f64::from(self.rnd.next() % 10);
                frame.pixels[(oy + y) * w + ox + x] = v.min(255.0) as u8;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
        Ok(Some(frame))
    }
}

fn camera(codec: CodecChoice, body: &[u8]) -> FakeCamera {
    let sender = AnySender::from_file(codec, "cam.bin", "", body, 500, 21).unwrap();
    let tx = Transmitter::new(sender, QrConfig::default(), Layout::default(), 1).unwrap();
    FakeCamera {
        tx,
        shot: 0,
        rnd: SplitMix32::new(4),
    }
}

#[test]
fn receives_a_luminifer_movie_through_a_simulated_camera() {
    let mut r = SplitMix32::new(8);
    let body: Vec<u8> = (0..6000).map(|_| r.next() as u8).collect();
    let (mut updates, mut found, mut failed) = (0, 0, 0);
    let mut last_counts = None;
    let outcome = run(
        Box::new(camera(CodecChoice::Luminifer, &body)),
        &mut Scanner::new(),
        Options {
            workers: 3,
            timeout: Some(Duration::from_secs(60)),
        },
        |u| {
            updates += 1;
            last_counts = u.blocks.as_ref().map(|m| m.counts());
            found += u.detections.len();
            failed += u.detections.iter().filter(|d| d.payload.is_none()).count();
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    match outcome {
        Outcome::Received(file, stats) => {
            assert_eq!(file.bytes, body);
            assert!(stats.codes >= 13, "Kt is 13 at 479-byte symbols");
            assert!(updates > 0);
            let (_, _, missing) = last_counts.expect("a block map on the final update");
            assert_eq!(missing, 0, "the completing update shows every block in");
            eprintln!(
                "{updates} frames scanned, {found} codes found, {failed} failed to decode, {} codes read",
                stats.codes
            );
            assert!(failed * 4 < found, "most codes in view should decode");
        }
        Outcome::Stopped(s) => panic!("stopped: {s:?}"),
    }
}

#[test]
fn breaking_stops_the_pipeline() {
    let outcome = run(
        Box::new(camera(CodecChoice::Decimen, &{
            let mut r = SplitMix32::new(9);
            (0..50_000).map(|_| r.next() as u8).collect::<Vec<u8>>()
        })),
        &mut Scanner::new(),
        Options::default(),
        |u| {
            if u.stats.scanned >= 3 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .unwrap();
    assert!(matches!(outcome, Outcome::Stopped(s) if s.scanned == 3));
}
