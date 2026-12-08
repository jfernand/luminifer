//! `optic-movie encode` turns a file into a QR movie; `optic-movie decode` gets it back.

use std::path::Path;
use std::process::ExitCode;

use optic::args::{Args, SEND_FLAGS, transmitter};
use optic::{FrameSource, Scanner};
use optic_movie::{MovieConfig, receive_movie, write_movie};

const USAGE: &str = "\
usage:
  optic-movie encode [options] FILE MOVIE   MOVIE: .apng, .mp4, .mov, .mkv or .webm
      --codec decimen|luminifer               erasure code (default decimen)
      --frame-bytes N                       bytes per QR code (default 2953)
      --codes N                             QR codes per frame (default 1)
      --px N                                pixels per module (default 4)
      --fps N                               frames per second (default 10)
      --frames N                            movie frames (default: one Decimen cycle,
                                            which loops cleanly, or 1.5 x Kt for luminifer)
      --lossless                            lossless H.264/VP9 (less widely playable)
  optic-movie decode [--out DIR] MOVIE      play MOVIE into a receiver; write the file";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("encode") => encode(&args[1..]),
        Some("decode") => decode(&args[1..]),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn encode(args: &[String]) -> Result<(), String> {
    let o = Args::parse(args, &[SEND_FLAGS, &["fps", "frames"]].concat())?;
    let [file, movie] = o.rest.as_slice() else {
        return Err(USAGE.to_string());
    };
    let mut tx = transmitter(&o, file)?;
    let codes = tx.codes_per_image() as u32;
    let default = tx.source().loop_frames().div_ceil(codes);
    let config = MovieConfig {
        fps: o.parsed("fps", 10)?,
        frames: o.parsed("frames", default)?,
        lossless: o.has("lossless"),
    };
    write_movie(&mut tx, Path::new(movie), &config).map_err(|e| e.to_string())?;
    let (w, h) = tx.image_px();
    let secs = f64::from(config.frames) / f64::from(config.fps);
    let size = std::fs::metadata(movie).map(|m| m.len()).unwrap_or(0);
    eprintln!(
        "wrote {movie}: {} frames of {w}x{h} at {} fps ({secs:.1} s, {size} bytes, {} QR codes of {} bytes)",
        config.frames,
        config.fps,
        config.frames * codes,
        tx.source().frame_len()
    );
    Ok(())
}

fn decode(args: &[String]) -> Result<(), String> {
    let o = Args::parse(args, &["out"])?;
    let [movie] = o.rest.as_slice() else {
        return Err(USAGE.to_string());
    };
    let mut scanner = Scanner::new();
    match receive_movie(Path::new(movie), &mut scanner).map_err(|e| e.to_string())? {
        Some((file, frames)) => {
            eprintln!("received after {frames} movie frames");
            if let Some(text) = file.snippet_text() {
                println!("{text}");
                return Ok(());
            }
            let dir = Path::new(o.value("out").unwrap_or("."));
            let path = dir.join(&file.name);
            if path.exists() {
                return Err(format!("{} exists; not overwriting", path.display()));
            }
            std::fs::write(&path, &file.bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            eprintln!(
                "wrote {} ({} bytes, {}, SHA-256 verified)",
                path.display(),
                file.bytes.len(),
                file.media_type
            );
            Ok(())
        }
        None => Err("the movie ended before the transfer completed".to_string()),
    }
}
