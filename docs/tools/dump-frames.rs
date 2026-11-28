//! Writes a lossy Rust-sent stream for the TypeScript receiver (see record.sh).
use decimen::{Sender, SenderConfig};
fn main() {
    let out = std::env::args().nth(1).unwrap();
    let text: String = (0..3000).map(|i| format!("rust line {i}\n")).collect();
    let config = SenderConfig { frame_bytes: 700, session_id: 0x4242, flags: 0 };
    let s = Sender::from_file("from-rust.txt", "text/plain", text.as_bytes(), config).unwrap();
    let n = s.cycle_length() * 2;
    let mut buf = n.to_le_bytes().to_vec();
    for seq in (0..n).filter(|seq| seq % 7 != 3) {
        let f = s.frame(seq);
        buf.extend((f.len() as u16).to_le_bytes());
        buf.extend(f);
    }
    std::fs::write(out, buf).unwrap();
}
