// A scanner: one camera frame in, the QR codes found in it out. It keeps no
// state, so the receive page runs several of these at once.
import init, { scan_rgba } from './pkg/optic_web.js';

const ready = init();

self.onmessage = async (e) => {
  await ready;
  const { width, height, buffer } = e.data;
  const t0 = performance.now();
  const found = scan_rgba(width, height, new Uint8Array(buffer));
  self.postMessage({ found, width, height, ms: performance.now() - t0 }, [found.buffer]);
};
