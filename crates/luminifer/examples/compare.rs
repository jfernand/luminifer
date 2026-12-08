//! LT carousel (decimen) vs RaptorQ (luminifer): frames a receiver must see, and
//! wall-clock positions the sender must emit, under i.i.d. frame loss.
//!
//!     cargo run --release -p luminifer --example compare [bytes] [frame_bytes] [trials]

use std::time::Instant;

use decimen::hash::SplitMix32;

fn noise(n: usize) -> Vec<u8> {
    let mut r = SplitMix32::new(0x5eed);
    (0..n).map(|_| r.next() as u8).collect()
}

struct Run {
    fed: u64,
    emitted: u64,
}

fn lt(container: &[u8], frame_bytes: usize, session: u16, drop: f64, seed: u32) -> Run {
    let s = decimen::Sender::new(
        container,
        decimen::SenderConfig {
            frame_bytes,
            session_id: session,
            flags: 0,
        },
    )
    .unwrap();
    let mut rx = decimen::Receiver::default();
    let mut rnd = SplitMix32::new(seed);
    let (mut fed, mut seq) = (0, 0u32);
    loop {
        let keep = f64::from(rnd.next()) / 4_294_967_296.0 >= drop;
        if keep {
            fed += 1;
            if let decimen::Event::Completed(_) = rx.receive(&s.frame(seq)) {
                return Run {
                    fed,
                    emitted: u64::from(seq) + 1,
                };
            }
        }
        seq += 1;
    }
}

fn rq(s: &luminifer::Sender, drop: f64, seed: u32) -> Run {
    let mut rx = luminifer::Receiver::default();
    let mut rnd = SplitMix32::new(seed);
    let (mut fed, mut seq) = (0, 0u32);
    loop {
        let keep = f64::from(rnd.next()) / 4_294_967_296.0 >= drop;
        if keep {
            fed += 1;
            match rx.receive(&s.frame(seq)) {
                luminifer::Event::Completed(_) => {
                    return Run {
                        fed,
                        emitted: u64::from(seq) + 1,
                    };
                }
                luminifer::Event::Failed { error, .. } => panic!("luminifer failed: {error:?}"),
                _ => {}
            }
        }
        seq += 1;
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let bytes = *args.first().unwrap_or(&1_048_576);
    let frame_bytes = *args.get(1).unwrap_or(&2953);
    let trials = *args.get(2).unwrap_or(&10) as u32;
    // Each codec carries its own container: DCF2 for decimen, LCF1 for luminifer.
    // The payload is noise, so neither deflates it and the two are within a few
    // bytes of each other.
    let body = noise(bytes);
    let packed = decimen::container::pack(
        "f.bin",
        "application/octet-stream",
        &body,
        Default::default(),
    )
    .unwrap();
    let c = &packed.container;
    let lc = luminifer::container::pack("f.bin", "application/octet-stream", &body).unwrap();

    let t = Instant::now();
    let rs = luminifer::Sender::new(
        &lc,
        luminifer::SenderConfig {
            frame_bytes,
            session_id: 9,
            ..Default::default()
        },
    )
    .unwrap();
    let rq_setup = t.elapsed();
    let k_lt = decimen::Sender::new(
        c,
        decimen::SenderConfig {
            frame_bytes,
            session_id: 9,
            flags: 0,
        },
    )
    .unwrap()
    .k();
    println!(
        "payload {bytes} B, frame {frame_bytes} B, LT k = {k_lt}, RaptorQ Kt = {} (Z = {}), raptorq encoder setup {:.1} ms",
        rs.total_symbols(),
        rs.header().geometry.source_blocks,
        rq_setup.as_secs_f64() * 1e3
    );
    println!(
        "| loss | LT fed/k (mean · worst) | RQ fed/Kt (mean · worst) | LT emitted/k (mean · worst) | RQ emitted/Kt (mean · worst) | LT ms | RQ ms |"
    );
    println!("|---|---|---|---|---|---|---|");
    for drop in [0.0, 0.05, 0.1, 0.2, 0.3, 0.5] {
        let (mut a, mut b, mut c2, mut d) = (vec![], vec![], vec![], vec![]);
        let (mut tl, mut tr) = (0.0, 0.0);
        for trial in 0..trials {
            let t = Instant::now();
            let r = lt(c, frame_bytes, 9 + trial as u16, drop, 1000 + trial);
            tl += t.elapsed().as_secs_f64();
            a.push(r.fed as f64 / f64::from(k_lt));
            c2.push(r.emitted as f64 / f64::from(k_lt));
            let t = Instant::now();
            let r = rq(&rs, drop, 1000 + trial);
            tr += t.elapsed().as_secs_f64();
            let kt = f64::from(rs.total_symbols());
            b.push(r.fed as f64 / kt);
            d.push(r.emitted as f64 / kt);
        }
        let s = |v: &[f64]| {
            format!(
                "{:.3} · {:.3}",
                v.iter().sum::<f64>() / v.len() as f64,
                v.iter().cloned().fold(0.0, f64::max)
            )
        };
        println!(
            "| {:.0}% | {} | {} | {} | {} | {:.0} | {:.0} |",
            drop * 100.0,
            s(&a),
            s(&b),
            s(&c2),
            s(&d),
            tl * 1e3 / f64::from(trials),
            tr * 1e3 / f64::from(trials)
        );
    }
}
