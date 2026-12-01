// Transfer speed, in bytes of the packed stream per second. Only useful
// symbols count, so repeated codes and codes that fail to decode add nothing.

const WINDOW_MS = 3000; // the current speed is measured over this long
const SETTLE_MS = 1000; // and not before the window holds this much

export class SpeedMeter {
  constructor(now) {
    this.startedAt = now;
    this.now = now;
    this.bytes = 0;
    this.total = 0;
    this.peak = 0;
    this.samples = [[now, 0]];
  }

  // `useful` of `needed` symbols have arrived, in a stream of `total` bytes.
  update(now, useful, needed, total) {
    this.now = now;
    this.total = total;
    this.bytes = needed ? (Math.min(useful, needed) / needed) * total : 0;
    this.samples.push([now, this.bytes]);
    // Keep one sample at or before the window's edge, to measure from.
    while (this.samples.length > 2 && now - this.samples[1][0] >= WINDOW_MS) this.samples.shift();
    this.peak = Math.max(this.peak, this.current() ?? 0);
  }

  // Seconds since the stream's first code.
  seconds() {
    return (this.now - this.startedAt) / 1000;
  }

  // Bytes per second over the window, or null until there is enough to measure.
  current() {
    const [t, b] = this.samples[0];
    const dt = this.now - t;
    return dt < SETTLE_MS ? null : ((this.bytes - b) * 1000) / dt;
  }

  // Bytes per second since the first code.
  average() {
    return this.rateOf(this.bytes);
  }

  // What `bytes` over the whole transfer comes to, per second.
  rateOf(bytes) {
    const s = this.seconds();
    return s * 1000 < SETTLE_MS ? null : bytes / s;
  }

  // Seconds left at the average speed, or null if that isn't known.
  remaining() {
    const r = this.average();
    return r ? (this.total - this.bytes) / r : null;
  }
}

export function formatBytes(n) {
  if (n < 1024) return `${Math.round(n)} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

export function formatSpeed(r) {
  return r === null ? '–' : `${formatBytes(r)}/s`;
}

export function formatTime(s) {
  if (s === null) return '–';
  if (s < 60) return `${Math.ceil(s)} s`;
  const t = Math.ceil(s);
  return t < 3600
    ? `${Math.floor(t / 60)} min ${t % 60} s`
    : `${Math.floor(t / 3600)} h ${Math.floor((t % 3600) / 60)} min`;
}
