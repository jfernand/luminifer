// Receive: camera frames in, a verified file out.
//
// The page grabs the newest camera frame for whichever scan worker is free,
// so a slow scan never builds a queue: frames that arrive while every worker
// is busy are skipped, as in optic-cam. Each worker's result goes to one
// WebReceiver on this thread.
import init, { WebReceiver } from './pkg/optic_web.js';
import { SpeedMeter, formatBytes, formatSpeed, formatTime } from './speed.js';

const $ = (id) => document.getElementById(id);
const COLORS = ['#2a2d32', '#57c27a', '#f2b233']; // missing, received, recovered

const ready = init();
let receiver = null;
let stream = null;
let workers = [];
let running = false;
let meter = null; // the current stream's speed
let streams = 0; // streams started, to notice a new one
let framesScanned = 0;
let lastFrameTime = -1;
const recent = []; // [time, decoded] for the codes-per-second figure

const video = $('video');
const grab = document.createElement('canvas');
const grabCtx = grab.getContext('2d', { willReadFrequently: true });

async function openCamera(deviceId) {
  stream?.getTracks().forEach((t) => t.stop());
  const constraints = {
    width: { ideal: 1920 },
    height: { ideal: 1080 },
    ...(deviceId ? { deviceId: { exact: deviceId } } : { facingMode: { ideal: 'environment' } }),
  };
  stream = await navigator.mediaDevices.getUserMedia({ video: constraints, audio: false });
  $('video').srcObject = stream;
  await $('video').play();
}

async function listCameras() {
  const cams = (await navigator.mediaDevices.enumerateDevices()).filter((d) => d.kind === 'videoinput');
  const select = $('camera');
  const current = stream?.getVideoTracks()[0]?.getSettings().deviceId;
  select.replaceChildren(
    ...cams.map((c, i) => {
      const o = document.createElement('option');
      o.value = c.deviceId;
      o.textContent = c.label || `Camera ${i + 1}`;
      o.selected = c.deviceId === current;
      return o;
    }),
  );
  $('camera-field').classList.toggle('hidden', cams.length < 2);
}

$('camera').addEventListener('change', (e) => openCamera(e.target.value).catch(showError));

function showError(e) {
  const name = e?.name ?? '';
  $('message').textContent =
    name === 'NotAllowedError'
      ? 'The camera was blocked. Allow camera access for this site, then reload.'
      : name === 'NotFoundError'
        ? 'No camera was found.'
        : String(e?.message ?? e);
}

$('start').addEventListener('click', async () => {
  $('start').disabled = true;
  $('message').textContent = '';
  try {
    await ready;
    await openCamera();
    await listCameras();
  } catch (e) {
    showError(e);
    $('start').disabled = false;
    return;
  }
  receiver = new WebReceiver();
  $('live').classList.remove('hidden');
  $('start').classList.add('hidden');
  startScanning();
});

function startScanning() {
  const n = Math.max(1, Math.min(4, (navigator.hardwareConcurrency || 2) - 1));
  workers = Array.from({ length: n }, () => {
    const w = new Worker('scan-worker.js', { type: 'module' });
    w.busy = false;
    w.onmessage = (e) => onScanned(w, e.data);
    w.onerror = (e) => showError(e.message || 'A scanner failed to start.');
    return w;
  });
  running = true;
  pump();
}

// Hand the newest frame to an idle worker, at most once per camera frame.
function pump() {
  if (!running) return;
  const idle = workers.find((w) => !w.busy);
  const w = video.videoWidth;
  const h = video.videoHeight;
  if (idle && w && h && video.currentTime !== lastFrameTime) {
    lastFrameTime = video.currentTime;
    if (grab.width !== w || grab.height !== h) {
      grab.width = w;
      grab.height = h;
    }
    grabCtx.drawImage(video, 0, 0, w, h);
    const { data } = grabCtx.getImageData(0, 0, w, h);
    idle.busy = true;
    idle.postMessage({ width: w, height: h, buffer: data.buffer }, [data.buffer]);
  }
  if (video.requestVideoFrameCallback) video.requestVideoFrameCallback(pump);
  else requestAnimationFrame(pump);
  // A worker freeing up between camera frames is picked up on the next one.
}

function onScanned(worker, { found, width, height }) {
  worker.busy = false;
  if (!running) return;
  framesScanned++;
  drawOverlay(found, width, height);
  const before = receiver.codes_decoded();
  const completed = receiver.feed(found);
  const decoded = receiver.codes_decoded() - before;
  const now = performance.now();
  if (decoded) recent.push([now, decoded]);
  if (receiver.streams() !== streams) {
    streams = receiver.streams();
    meter = new SpeedMeter(now);
  }
  meter?.update(now, receiver.useful(), receiver.needed(), receiver.stream_bytes());
  while (recent.length && now - recent[0][0] > 3000) recent.shift();
  updateProgress();
  if (completed) finish();
}

// Outline each code found: green if it decoded, red if it didn't.
function drawOverlay(found, width, height) {
  const canvas = $('overlay');
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
  }
  const ctx = canvas.getContext('2d');
  ctx.clearRect(0, 0, width, height);
  ctx.lineWidth = Math.max(3, width / 300);
  const view = new DataView(found.buffer, found.byteOffset, found.byteLength);
  for (let at = 0; at + 37 <= found.length; ) {
    const decoded = found[at] === 1;
    ctx.strokeStyle = decoded ? '#57c27a' : '#e5604d';
    ctx.beginPath();
    for (let c = 0; c < 4; c++) {
      const x = view.getInt32(at + 1 + c * 8, true);
      const y = view.getInt32(at + 5 + c * 8, true);
      c ? ctx.lineTo(x, y) : ctx.moveTo(x, y);
    }
    ctx.closePath();
    ctx.stroke();
    at += 37 + view.getUint32(at + 33, true);
  }
}

function updateProgress() {
  const useful = Number(receiver.useful());
  const needed = Number(receiver.needed());
  const message = receiver.message();
  $('message').textContent = message ?? '';
  if (needed) {
    $('progress').max = needed;
    $('progress').value = useful;
  }
  const perSecond = recent.reduce((s, [, n]) => s + n, 0) / 3;
  const found = Number(receiver.codes_found());
  const decoded = Number(receiver.codes_decoded());
  $('stats').textContent = meter
    ? `${useful} of ${needed} symbols · ${perSecond.toFixed(1)} codes/s · ${decoded} of ${found} codes read`
    : `Waiting for the first code… ${framesScanned} frames scanned, ${found} codes seen`;
  $('speed').classList.toggle('hidden', !meter);
  if (meter) {
    showFigures($('speed'), [
      ['Speed now', formatSpeed(meter.current())],
      ['Average', formatSpeed(meter.average())],
      ['Peak', formatSpeed(meter.peak || null)],
      ['Received', `${formatBytes(meter.bytes)} of ${formatBytes(meter.total)}`],
      ['Elapsed', formatTime(Math.floor(meter.seconds()))],
      ['Remaining', formatTime(meter.remaining())],
    ]);
  }
  drawBlocks();
}

// Fill a <dl> with [label, value] pairs. Values are set as text: some come
// from the sender.
function showFigures(dl, figures) {
  dl.replaceChildren(
    ...figures.map(([label, value]) => {
      const div = document.createElement('div');
      const dt = document.createElement('dt');
      const dd = document.createElement('dd');
      dt.textContent = label;
      dd.textContent = value;
      div.append(dt, dd);
      return div;
    }),
  );
}

function drawBlocks() {
  const states = receiver.block_states();
  const canvas = $('blocks');
  if (!states.length) return;
  const cols = Math.ceil(Math.sqrt(states.length * 4));
  const rows = Math.ceil(states.length / cols);
  if (canvas.width !== cols || canvas.height !== rows) {
    canvas.width = cols;
    canvas.height = rows;
    canvas.style.height = `${Math.max(24, (canvas.clientWidth * rows) / cols)}px`;
  }
  const ctx = canvas.getContext('2d');
  ctx.fillStyle = '#000';
  ctx.fillRect(0, 0, cols, rows);
  for (let s = 0; s <= 2; s++) {
    ctx.fillStyle = COLORS[s];
    states.forEach((v, i) => {
      if (v === s) ctx.fillRect(i % cols, Math.floor(i / cols), 1, 1);
    });
  }
}

function finish() {
  running = false;
  workers.forEach((w) => w.terminate());
  stream?.getTracks().forEach((t) => t.stop());
  const bytes = receiver.file_bytes();
  const name = receiver.file_name();
  const type = receiver.media_type();
  const url = URL.createObjectURL(new Blob([bytes], { type }));
  const link = $('download');
  link.href = url;
  link.download = name;
  $('done-name').textContent = name;
  $('done-info').innerText =
    `${formatBytes(bytes.length)} · ${type}\n` +
    `SHA-256 verified: ${receiver.sha256_hex()}\n` +
    `${receiver.codes_decoded()} codes read for ${receiver.needed()} symbols`;
  showFigures($('done-speed'), [
    ['Time', `${meter.seconds().toFixed(1)} s`],
    ['Average', formatSpeed(meter.average())],
    ['Peak', formatSpeed(meter.peak || null)],
    ['Sent', formatBytes(meter.total)],
    ['File speed', formatSpeed(meter.rateOf(bytes.length))],
  ]);
  $('live').classList.add('hidden');
  $('done').classList.remove('hidden');
  link.click();
}

$('again').addEventListener('click', () => location.reload());
