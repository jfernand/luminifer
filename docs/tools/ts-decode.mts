import { readFileSync } from "node:fs";
const R = process.argv[2];
const { LTDecoder } = await import(`${R}/shared/fountain.ts`);
const P = await import(`${R}/shared/protocol.ts`);
const b = readFileSync(process.argv[3]);
let pos = 4, dec: any = null, last: any = null;
while (pos < b.length && !dec?.isComplete) {
  const len = b[pos] | (b[pos + 1] << 8); const f = new Uint8Array(b.subarray(pos + 2, pos + 2 + len)); pos += 2 + len;
  const p = P.parseFrame(f); if (!p) throw new Error("TS rejected a Rust frame");
  dec ??= new LTDecoder(p.header.k, p.header.blockLen, p.header.sessionId, p.header.totalLen); last = p.header;
  dec.addFrame(p.header.seq, p.block);
}
const c = dec.assemble(); if (P.fnv1a(c) !== last.payloadFnv) throw new Error("fnv");
const file = await P.unpackFile(c);
console.log(file.name, file.type, file.compression, file.bytes.length, "sha ok:", await P.verifyFile(file));
