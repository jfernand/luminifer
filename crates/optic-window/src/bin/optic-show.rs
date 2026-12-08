//! `optic-show FILE`: show a file as a live stream of QR codes.

use std::process::ExitCode;
use std::time::Duration;

use optic::args::{Args, SEND_FLAGS, transmitter};
use optic_window::{ShowConfig, show};

const USAGE: &str = "\
usage: optic-show [options] FILE
    --codec decimen|luminifer     erasure code (default decimen)
    --frame-bytes N             bytes per QR code (default 2953)
    --codes N                   QR codes per image (default 1)
    --px N                      pixels per module before window scaling (default 4)
    --fps N                     images per second (default 15)
    --fullscreen                start fullscreen
    --exit-after SECS           close by itself after SECS seconds
keys: Space pause · F / F11 fullscreen · Esc / Q quit";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let o = Args::parse(args, &[SEND_FLAGS, &["fps", "exit-after"]].concat())?;
    let [file] = o.rest.as_slice() else {
        return Err(USAGE.to_string());
    };
    let tx = transmitter(&o, file)?;
    let exit_after: Option<f64> = o
        .value("exit-after")
        .map(|v| v.parse().map_err(|_| format!("--exit-after: {v}")))
        .transpose()?;
    let config = ShowConfig {
        fps: o.parsed("fps", 15.0)?,
        fullscreen: o.has("fullscreen"),
        title: format!("optic — {file}"),
        exit_after: exit_after.map(Duration::from_secs_f64),
        ..Default::default()
    };
    let stats = show(tx, config).map_err(|e| e.to_string())?;
    eprintln!(
        "shown {} images in {} s ({} late)",
        stats.shown, stats.seconds, stats.late
    );
    Ok(())
}
