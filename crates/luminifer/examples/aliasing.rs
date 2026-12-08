//! Periodic loss in step with Decimen's carousel: frames a receiver must be
//! shown when every third group of `g` consecutive frames is lost.
//!
//!     cargo run --release -p luminifer --example aliasing

use decimen::hash::SplitMix32;

fn main() {
    let mut r = SplitMix32::new(0x5eed);
    let body: Vec<u8> = (0..50_000).map(|_| r.next() as u8).collect();
    let c = decimen::container::pack("f", "", &body, Default::default())
        .unwrap()
        .container;
    // luminifer reads only its own container, LCF1.
    let lc = luminifer::container::pack("f", "", &body).unwrap();
    println!(
        "| group g | loss pattern | LT emitted (k = {}) | RQ emitted (Kt) |",
        decimen::Sender::new(&c, Default::default()).unwrap().k()
    );
    println!("|---|---|---|---|");
    for g in [1u32, 2, 4, 6] {
        let lost = |seq: u32| (seq / g) % 3 == 1;
        let d = decimen::Sender::new(
            &c,
            decimen::SenderConfig {
                session_id: 9,
                ..Default::default()
            },
        )
        .unwrap();
        let mut rx = decimen::Receiver::default();
        let lt = (0..20_000u32)
            .find(|&s| !lost(s) && matches!(rx.receive(&d.frame(s)), decimen::Event::Completed(_)));
        let l = luminifer::Sender::new(
            &lc,
            luminifer::SenderConfig {
                session_id: 9,
                ..Default::default()
            },
        )
        .unwrap();
        let mut rx = luminifer::Receiver::default();
        let rq = (0..20_000u32).find(|&s| {
            !lost(s) && matches!(rx.receive(&l.frame(s)), luminifer::Event::Completed(_))
        });
        let show = |v: Option<u32>| v.map_or("never (20,000)".to_string(), |s| (s + 1).to_string());
        println!(
            "| {g} | lose frames {g}..{} of every {} | {} | {} (Kt = {}) |",
            2 * g - 1,
            3 * g,
            show(lt),
            show(rq),
            l.total_symbols()
        );
    }
}
