// Send: a file in, QR codes on screen, one frame of the luminifer stream each.
import init, { WebSender } from './pkg/optic_web.js';

const $ = (id) => document.getElementById(id);
const QUIET = 4; // modules of white around each code, as the QR standard asks

let file = null;
let sender = null;
let running = false;
let wakeLock = null;

const ready = init();

function formatBytes(n) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

function formatTime(s) {
  if (s < 90) return `${Math.round(s)} s`;
  return `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`;
}

function choose(f) {
  file = f;
  $('drop-text').textContent = f ? `${f.name} · ${formatBytes(f.size)}` : 'Choose a file, or drop it here';
  $('start').disabled = !f;
  $('message').textContent = '';
  describe();
}

// An estimate before packing: the file isn't compressed yet, so Kt may be lower.
function describe() {
  if (!file) {
    $('info').textContent = '';
    return;
  }
  const frameBytes = Number($('frame-bytes').value);
  const rate = Number($('rate').value);
  const symbols = Math.ceil((file.size + 64) / (frameBytes - 21));
  $('info').textContent = `About ${symbols} codes, ${formatTime(symbols / rate)} if every one is caught (less if the file compresses).`;
}

$('file').addEventListener('change', (e) => choose(e.target.files[0] ?? null));
$('frame-bytes').addEventListener('change', describe);
$('rate').addEventListener('change', describe);

const drop = $('drop');
for (const type of ['dragenter', 'dragover']) {
  drop.addEventListener(type, (e) => {
    e.preventDefault();
    drop.classList.add('over');
  });
}
for (const type of ['dragleave', 'drop']) {
  drop.addEventListener(type, () => drop.classList.remove('over'));
}
drop.addEventListener('drop', (e) => {
  e.preventDefault();
  if (e.dataTransfer.files.length) choose(e.dataTransfer.files[0]);
});

async function keepAwake() {
  try {
    wakeLock = await navigator.wakeLock?.request('screen');
  } catch {
    // Not supported, or refused: the screen may dim, which the receiver will notice.
  }
}

document.addEventListener('visibilitychange', () => {
  if (running && document.visibilityState === 'visible') keepAwake();
});

$('start').addEventListener('click', async () => {
  $('start').disabled = true;
  $('message').textContent = '';
  try {
    await ready;
    const bytes = new Uint8Array(await file.arrayBuffer());
    const session = crypto.getRandomValues(new Uint16Array(1))[0] || 1;
    sender?.free();
    sender = new WebSender(file.name, file.type, bytes, Number($('frame-bytes').value), session);
  } catch (e) {
    $('message').textContent = String(e);
    $('start').disabled = false;
    return;
  }
  start();
});

$('stop').addEventListener('click', stop);
$('fullscreen').addEventListener('click', () => {
  const stage = $('stage');
  if (document.fullscreenElement) document.exitFullscreen();
  else stage.requestFullscreen?.().catch(() => {});
});
if (!document.documentElement.requestFullscreen) $('fullscreen').classList.add('hidden');

// The code is drawn one pixel per module on a small canvas, then scaled up by
// a whole number so every module has the same size on screen.
const small = document.createElement('canvas');
const smallCtx = small.getContext('2d');

function layout(width) {
  const side = width + 2 * QUIET;
  small.width = small.height = side;
  const canvas = $('code');
  const dpr = window.devicePixelRatio || 1;
  const bar = document.querySelector('#stage .bar').offsetHeight;
  const room = Math.min(window.innerWidth, window.innerHeight - bar) * dpr;
  const scale = Math.max(1, Math.floor(room / side));
  canvas.width = canvas.height = side * scale;
  canvas.style.width = canvas.style.height = `${(side * scale) / dpr}px`;
}

function draw(seq) {
  const width = sender.symbol_width();
  const side = width + 2 * QUIET;
  const modules = sender.modules(seq);
  const image = smallCtx.createImageData(side, side);
  image.data.fill(255);
  for (let y = 0; y < width; y++) {
    for (let x = 0; x < width; x++) {
      if (modules[y * width + x]) {
        const i = ((y + QUIET) * side + x + QUIET) * 4;
        image.data[i] = image.data[i + 1] = image.data[i + 2] = 0;
      }
    }
  }
  smallCtx.putImageData(image, 0, 0);
  const canvas = $('code');
  const ctx = canvas.getContext('2d');
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(small, 0, 0, canvas.width, canvas.height);
}

function start() {
  running = true;
  $('stage').classList.remove('hidden');
  layout(sender.symbol_width());
  keepAwake();
  const rate = Number($('rate').value);
  const kt = sender.total_symbols();
  const info = `${file.name} · Kt ${kt} · QR ${sender.qr_version()} · ${rate}/s`;
  let t0 = null;
  let shown = -1;
  const tick = (t) => {
    if (!running) return;
    t0 ??= t;
    // Which code is due now. Each stays up for 1/rate s, a whole number of
    // display refreshes at 60 Hz for the rates offered.
    const seq = Math.floor(((t - t0) * rate) / 1000);
    if (seq !== shown) {
      shown = seq;
      draw(seq);
      const passes = seq / kt;
      $('status').textContent = `${info} · code ${seq + 1} (${passes.toFixed(2)}× Kt)`;
    }
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}

function stop() {
  running = false;
  $('stage').classList.add('hidden');
  if (document.fullscreenElement) document.exitFullscreen();
  wakeLock?.release().catch(() => {});
  wakeLock = null;
  $('start').disabled = !file;
}

window.addEventListener('resize', () => {
  if (running) layout(sender.symbol_width());
});
