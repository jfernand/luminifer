//! File → movie → file, for each format. The ffmpeg formats are skipped when
//! ffmpeg isn't installed.

use std::path::PathBuf;

use decimen::hash::SplitMix32;
use optic::{AnySender, CodecChoice, Layout, QrConfig, Scanner, Transmitter};
use optic_movie::{MovieConfig, receive_movie, write_movie};

fn has_ffmpeg() -> bool {
    std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("optic-movie-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn roundtrip(codec: CodecChoice, ext: &str, lossless: bool) {
    let mut r = SplitMix32::new(1);
    let body: Vec<u8> = (0..12_000).map(|_| r.next() as u8).collect();
    let sender = AnySender::from_file(codec, "m.bin", "", &body, 1000, 77).unwrap();
    let frames = sender.loop_frames();
    let mut tx = Transmitter::new(sender, QrConfig::default(), Layout::default(), 1).unwrap();
    let path = tmp(&format!("{codec:?}-{lossless}.{ext}"));
    write_movie(
        &mut tx,
        &path,
        &MovieConfig {
            fps: 10,
            frames,
            lossless,
        },
    )
    .unwrap();
    let (file, _) = receive_movie(&path, &mut Scanner::new())
        .unwrap()
        .expect("movie completes the transfer");
    assert_eq!(file.bytes, body);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn apng_both_codecs() {
    roundtrip(CodecChoice::Decimen, "apng", false);
    roundtrip(CodecChoice::Luminifer, "apng", false);
}

#[test]
fn h264_lossy_and_lossless() {
    if !has_ffmpeg() {
        eprintln!("ffmpeg not installed; skipped");
        return;
    }
    roundtrip(CodecChoice::Decimen, "mp4", false);
    roundtrip(CodecChoice::Luminifer, "mkv", true);
}

#[test]
fn vp9() {
    if !has_ffmpeg() {
        eprintln!("ffmpeg not installed; skipped");
        return;
    }
    roundtrip(CodecChoice::Luminifer, "webm", false);
}
