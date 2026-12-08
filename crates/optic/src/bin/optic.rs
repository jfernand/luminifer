//! `optic send` writes a file as a sequence of QR images; `optic recv` reads them back.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use optic::Scanner;
use optic::args::Args;

const USAGE: &str = "\
usage:
  optic send [options] FILE OUTDIR    write FILE as PNG frames into OUTDIR
      --codec decimen|luminifer         erasure code (default decimen)
      --frame-bytes N                 bytes per QR code, header included (default 2953)
      --codes N                       QR codes per image (default 1)
      --images N                      images to write (default: two Decimen cycles,
                                      or 1.5 x Kt for luminifer)
      --px N                          pixels per module (default 4)
      --best-mask                     evaluate all 8 masks (slower)
  optic recv [--out DIR] PNG...       decode PNG frames; write the file into DIR (default .)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("send") => send(&args[1..]),
        Some("recv") => recv(&args[1..]),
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

fn send(args: &[String]) -> Result<(), String> {
    let o = Args::parse(args, &[optic::args::SEND_FLAGS, &["images"]].concat())?;
    let [file, outdir] = o.rest.as_slice() else {
        return Err(USAGE.to_string());
    };
    let mut tx = optic::args::transmitter(&o, file)?;
    let default = tx
        .source()
        .finite_frames()
        .div_ceil(tx.codes_per_image() as u32);
    let images: u32 = o.parsed("images", default)?;
    let outdir = Path::new(outdir);
    std::fs::create_dir_all(outdir).map_err(|e| format!("{}: {e}", outdir.display()))?;
    for tick in 0..images {
        let img: image::GrayImage = tx.image(tick).map_err(|e| e.to_string())?.into();
        let path = outdir.join(format!("frame-{tick:06}.png"));
        img.save(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let (w, h) = tx.image_px();
    eprintln!(
        "wrote {images} images of {w}x{h} px (QR {:?}) to {}",
        tx.version(),
        outdir.display()
    );
    Ok(())
}

/// `dir/name`, or `dir/name (1)` etc. if that exists: never overwrite.
fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = name
        .rsplit_once('.')
        .map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    (1..)
        .map(|i| dir.join(format!("{stem} ({i}){ext}")))
        .find(|p| !p.exists())
        .expect("unbounded")
}

fn recv(args: &[String]) -> Result<(), String> {
    let o = Args::parse(args, &["out"])?;
    if o.rest.is_empty() {
        return Err(USAGE.to_string());
    }
    let out = PathBuf::from(o.value("out").unwrap_or("."));
    let mut scanner = Scanner::new();
    let mut last_message = None;
    let (mut images, mut codes) = (0, 0);
    for p in &o.rest {
        let img = image::open(p).map_err(|e| format!("{p}: {e}"))?;
        images += 1;
        for event in scanner.scan_image(&optic::GrayImage::from(&img)) {
            codes += 1;
            if let Some(m) = event.message().filter(|m| last_message.as_ref() != Some(m)) {
                eprintln!("{m}");
                last_message = Some(m);
            }
            if let Some(file) = event.file() {
                eprintln!("\nreceived after {images} images, {codes} codes");
                if let Some(text) = file.snippet_text() {
                    println!("{text}");
                } else {
                    let path = free_path(&out, &file.name);
                    std::fs::write(&path, &file.bytes)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    eprintln!(
                        "wrote {} ({} bytes, {}, SHA-256 verified)",
                        path.display(),
                        file.bytes.len(),
                        file.media_type
                    );
                }
                return Ok(());
            }
            if let Some((have, need)) = event.progress() {
                eprint!("\r{}/{need} frames", have.min(need));
            }
        }
    }
    Err(format!(
        "\nincomplete after {images} images and {codes} QR codes"
    ))
}
