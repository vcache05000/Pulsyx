// Pulsyx Web Client: AudioWorklet (HTTPS/localhost) + Fallback AudioBufferSourceNode scheduler (plain HTTP)

const PACKET_MAGIC = 0x50;
const PACKET_VERSION = 1;
const HEADER_LEN = 12;
const PAYLOAD_PCM16 = 0;
const PAYLOAD_ADPCM = 1;
const PAYLOAD_SILENCE = 2;
const PAYLOAD_OPUS = 3;

const STEP_TABLE = [
  7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73,
  80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494,
  544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499,
  2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487,
  12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX_TABLE = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

function decodeAdpcmNibble(nibble, state) {
  const step = STEP_TABLE[state.idx];
  let delta = step >> 3;
  if (nibble & 4) delta += step;
  if (nibble & 2) delta += step >> 1;
  if (nibble & 1) delta += step >> 2;
  state.pred += nibble & 8 ? -delta : delta;
  if (state.pred > 32767) state.pred = 32767;
  else if (state.pred < -32768) state.pred = -32768;
  state.idx = Math.max(0, Math.min(88, state.idx + INDEX_TABLE[nibble & 0x0f]));
  return state.pred / 32768;
}

function decodePacket(buffer) {
  if (buffer.byteLength < HEADER_LEN) return null;
  const u8 = new Uint8Array(buffer);
  if (u8[0] !== PACKET_MAGIC || u8[1] !== PACKET_VERSION) return null;
  const view = new DataView(buffer);
  const payloadType = u8[2];
  const channels = u8[3];
  const seq = view.getUint32(4, true);

  if (payloadType === PAYLOAD_SILENCE) {
    return { seq, isSilence: true, left: null, right: null };
  }

  if (payloadType === PAYLOAD_PCM16) {
    const count = Math.floor((buffer.byteLength - HEADER_LEN) / (channels * 2));
    const left = new Float32Array(count);
    const right = new Float32Array(count);
    let off = HEADER_LEN;
    if (channels === 2) {
      for (let i = 0; i < count; i++) {
        left[i] = view.getInt16(off, true) / 32768;
        right[i] = view.getInt16(off + 2, true) / 32768;
        off += 4;
      }
    } else {
      for (let i = 0; i < count; i++) {
        const s = view.getInt16(off, true) / 32768;
        left[i] = s;
        right[i] = s;
        off += 2;
      }
    }
    return { seq, isSilence: false, left, right };
  }

  if (payloadType === PAYLOAD_ADPCM) {
    if (buffer.byteLength < HEADER_LEN + 2) return null;
    const count = view.getUint16(HEADER_LEN, true);
    if (count === 0) return null;
    const left = new Float32Array(count);
    const right = new Float32Array(count);
    let off = HEADER_LEN + 2;

    if (channels === 2) {
      const stL = { pred: view.getInt16(off, true), idx: Math.min(88, u8[off + 2]) };
      const stR = { pred: view.getInt16(off + 4, true), idx: Math.min(88, u8[off + 6]) };
      off += 8;
      left[0] = stL.pred / 32768;
      right[0] = stR.pred / 32768;
      for (let i = 1; i < count; i++) {
        const b = u8[off + i - 1];
        left[i] = decodeAdpcmNibble(b & 0x0f, stL);
        right[i] = decodeAdpcmNibble((b >> 4) & 0x0f, stR);
      }
    } else {
      const st = { pred: view.getInt16(off, true), idx: Math.min(88, u8[off + 2]) };
      off += 4;
      left[0] = right[0] = st.pred / 32768;
      let idx = 1;
      let byteIdx = 0;
      while (idx < count) {
        const b = u8[off + byteIdx++];
        left[idx] = right[idx] = decodeAdpcmNibble(b & 0x0f, st);
        idx++;
        if (idx < count) {
          left[idx] = right[idx] = decodeAdpcmNibble((b >> 4) & 0x0f, st);
          idx++;
        }
      }
    }
    return { seq, isSilence: false, left, right };
  }

  return null;
}

class FallbackAudioPlayer {
  constructor(ctx, destination, sampleRate) {
    this.ctx = ctx;
    this.sampleRate = sampleRate;
    this.analyser = ctx.createAnalyser();
    this.analyser.fftSize = 256;
    this.analyser.connect(destination);
    this.nextPlayTime = 0;
    this.targetSec = 0.05;
    this.waveData = new Float32Array(128);
    this.drops = 0;
  }

  setTargetLatencyMs(ms) {
    this.targetSec = Math.max(0.02, Math.min(0.3, ms / 1000));
  }

  reset() {
    this.nextPlayTime = 0;
    this.drops = 0;
  }

  ingestPacket(buffer) {
    const pkt = decodePacket(buffer);
    if (!pkt || pkt.isSilence || !pkt.left) return;
    this.ingestFloat32(pkt.left, pkt.right);
  }

  ingestFloat32(left, right) {
    const frames = left.length;
    if (frames === 0) return;
    const audioBuf = this.ctx.createBuffer(2, frames, this.sampleRate);
    audioBuf.copyToChannel(left, 0);
    audioBuf.copyToChannel(right || left, 1);

    const now = this.ctx.currentTime;
    if (this.nextPlayTime < now) {
      if (this.nextPlayTime > 0) this.drops++;
      this.nextPlayTime = now + this.targetSec;
    }

    const queuedSec = this.nextPlayTime - now;
    if (queuedSec > this.targetSec + 0.08) {
      this.drops++;
      this.nextPlayTime = now + this.targetSec;
    }

    const err = queuedSec - this.targetSec;
    const rate = 1.0 + Math.max(-0.005, Math.min(0.005, err * 0.1));

    const src = this.ctx.createBufferSource();
    src.buffer = audioBuf;
    src.playbackRate.value = rate;
    src.connect(this.analyser);
    src.start(this.nextPlayTime);

    this.nextPlayTime += frames / (this.sampleRate * rate);
  }

  getTelemetry() {
    const queuedMs = Math.max(0, (this.nextPlayTime - this.ctx.currentTime) * 1000);
    this.analyser.getFloatTimeDomainData(this.waveData);
    let sum = 0;
    for (let i = 0; i < this.waveData.length; i++) {
      sum += this.waveData[i] * this.waveData[i];
    }
    const rms = Math.sqrt(sum / this.waveData.length);
    return {
      bufferMs: queuedMs,
      drops: this.drops,
      rmsL: rms,
      rmsR: rms,
      waveform: this.waveData.slice(0, 64),
    };
  }
}

class OpusWebCodecsDecoder {
  constructor(onDecoded, onError) {
    this.onDecoded = onDecoded;
    this.onError = onError;
    this.decoder = null;
    this.channels = 0;
    this.tsUs = 0;
  }

  configure(channels) {
    if (typeof AudioDecoder === 'undefined' || typeof EncodedAudioChunk === 'undefined') {
      return false;
    }
    if (this.decoder && this.decoder.state === 'configured' && this.channels === channels) {
      return true;
    }
    this.close();
    this.channels = channels;
    this.tsUs = 0;
    this.decoder = new AudioDecoder({
      output: (audioData) => this.handleOutput(audioData),
      error: (err) => {
        console.warn('Opus AudioDecoder error:', err);
        if (this.onError) this.onError(err);
      },
    });
    this.decoder.configure({
      codec: 'opus',
      sampleRate: 48000,
      numberOfChannels: channels,
    });
    return true;
  }

  decode(opusBytes, frameCount) {
    if (!this.decoder || this.decoder.state !== 'configured') return;
    const durationUs = Math.round((frameCount / 48000) * 1_000_000);
    const chunk = new EncodedAudioChunk({
      type: 'key',
      timestamp: this.tsUs,
      duration: durationUs,
      data: opusBytes,
    });
    this.tsUs += durationUs;
    this.decoder.decode(chunk);
  }

  handleOutput(audioData) {
    try {
      const frames = audioData.numberOfFrames;
      const numCh = audioData.numberOfChannels;
      const fmt = audioData.format || 'f32-planar';
      let left = new Float32Array(frames);
      let right = new Float32Array(frames);

      if (fmt === 'f32-planar') {
        audioData.copyTo(left, { planeIndex: 0, format: 'f32-planar' });
        if (numCh > 1) {
          audioData.copyTo(right, { planeIndex: 1, format: 'f32-planar' });
        } else {
          right.set(left);
        }
      } else {
        const interleaved = new Float32Array(frames * numCh);
        audioData.copyTo(interleaved, { planeIndex: 0, format: 'f32' });
        for (let i = 0; i < frames; i++) {
          left[i] = interleaved[i * numCh];
          right[i] = numCh > 1 ? interleaved[i * numCh + 1] : left[i];
        }
      }
      this.onDecoded(left, right);
    } finally {
      audioData.close();
    }
  }

  reset() {
    this.close();
  }

  close() {
    if (this.decoder) {
      try {
        if (this.decoder.state !== 'closed') this.decoder.close();
      } catch {
        // Ignore close errors
      }
      this.decoder = null;
      this.channels = 0;
    }
  }
}

const el = {
  statusDot: document.getElementById('statusDot'),
  deviceLabel: document.getElementById('deviceLabel'),
  playBtn: document.getElementById('playBtn'),
  playIcon: document.getElementById('playIcon'),
  playText: document.getElementById('playText'),
  statusText: document.getElementById('statusText'),
  waveCanvas: document.getElementById('waveCanvas'),
  latencySlider: document.getElementById('latencySlider'),
  latencyVal: document.getElementById('latencyVal'),
  volumeSlider: document.getElementById('volumeSlider'),
  volumeVal: document.getElementById('volumeVal'),
  muteBtn: document.getElementById('muteBtn'),
  httpHint: document.getElementById('httpHint'),
  bgAudio: document.getElementById('bgAudio'),
  keepaliveAudio: document.getElementById('keepaliveAudio'),
  themeBtn: document.getElementById('themeBtn'),
  themeIcon: document.getElementById('themeIcon'),
  themeBtnLabel: document.getElementById('themeBtnLabel'),
  tuneBtn: document.getElementById('tuneBtn'),
  settingsSheet: document.getElementById('settingsSheet'),
  sheetBackdrop: document.getElementById('sheetBackdrop'),
  closeSheetBtn: document.getElementById('closeSheetBtn'),
  muteIcon: document.getElementById('muteIcon'),
  specFormat: document.getElementById('specFormat'),
  specCodec: document.getElementById('specCodec'),
  specBuffer: document.getElementById('specBuffer'),
  specFrame: document.getElementById('specFrame'),
};

const state = {
  playing: false,
  muted: false,
  codec: 'pcm16',
  opusSupported: false,
  channels: 2,
  targetLatencyMs: 50,
  sampleRate: 48000,
  frameMs: 10,
  ws: null,
  audioCtx: null,
  gainNode: null,
  mediaStreamDest: null,
  keepaliveConst: null,
  usingMediaBridge: false,
  silentWavUrl: null,
  artworkUrl: null,
  workletNode: null,
  fallbackPlayer: null,
  opusDecoder: null,
  usingWorklet: false,
  wakeLock: null,
  pingTimer: null,
  statsTimer: null,
  reconnectTimer: null,
  reconnectAttempts: 0,
  bytesThisSecond: 0,
  lastSeq: null,
  seqDrops: 0,
  workletDrops: 0,
  decoderDrops: 0,
  drops: 0,
  rttMs: 0,
  bufferMs: 0,
  rmsL: 0,
  rmsR: 0,
  peakL: 0,
  peakR: 0,
  isSilent: false,
  wasSilent: true,
  lastHistoryPush: 0,
  history: new Float32Array(64),
  onsetFlags: new Uint8Array(64),
  waveform: new Float32Array(64),
  rafId: null,
  canvasW: 720,
  canvasH: 164,
};

function syncAudioSpecs() {
  if (el.specFormat) {
    const khz = Math.round((state.sampleRate / 1000) * 10) / 10;
    const ch = state.channels === 2 ? 'Stereo' : 'Mono';
    el.specFormat.textContent = `${khz} kHz · ${ch}`;
  }
  if (el.specCodec) {
    const names = { opus: 'Opus', pcm16: 'PCM16', adpcm: 'ADPCM' };
    el.specCodec.textContent = names[state.codec] || state.codec.toUpperCase();
  }
  if (el.specBuffer) {
    el.specBuffer.textContent = `${state.targetLatencyMs} ms`;
  }
  if (el.specFrame) {
    el.specFrame.textContent = `${state.frameMs} ms`;
  }
}

async function fetchHostInfo() {
  try {
    const res = await fetch('/api/info', { cache: 'no-store' });
    if (!res.ok) return;
    const info = await res.json();
    state.sampleRate = info.sampleRate || 48000;
    state.frameMs = info.frameMs || 10;
    el.deviceLabel.textContent = info.deviceName || 'Windows System Audio';
    syncAudioSpecs();
  } catch {
    el.deviceLabel.textContent = 'Host unreachable';
  }
}

function applyTheme(mode) {
  const html = document.documentElement;
  html.classList.remove('dark', 'light');
  html.classList.add(mode);
  try {
    localStorage.setItem('pulsyx-theme', mode);
  } catch {
    // Ignore storage errors
  }
  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.setAttribute('content', mode === 'dark' ? '#141413' : '#181816');
  if (el.themeBtnLabel) {
    el.themeBtnLabel.textContent = mode === 'dark' ? 'Light Mode' : 'Dark Mode';
  }
  if (el.themeIcon) {
    el.themeIcon.innerHTML =
      mode === 'dark'
        ? '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/>'
        : '<path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/>';
  }
  if (!state.playing) drawVisualsFrame();
}

function initTheme() {
  let saved = 'dark';
  try {
    saved = localStorage.getItem('pulsyx-theme') || 'dark';
  } catch {
    saved = 'dark';
  }
  applyTheme(saved === 'light' ? 'light' : 'dark');
}

function openSettingsSheet(open) {
  el.settingsSheet.classList.toggle('hidden', !open);
  el.sheetBackdrop.classList.toggle('hidden', !open);
}

function applyProfile(profile) {
  document.querySelectorAll('#profileTabs .profile-btn').forEach((b) => {
    b.classList.toggle('active', b.dataset.profile === profile);
  });
  if (profile === 'studio') {
    setSelectedCodec('pcm16', false);
    setSelectedChannels(2, false);
    setTargetLatency(40);
  } else if (profile === 'balanced') {
    setSelectedCodec(state.opusSupported ? 'opus' : 'adpcm', false);
    setSelectedChannels(2, false);
    setTargetLatency(50);
  } else if (profile === 'saver') {
    setSelectedCodec(state.opusSupported ? 'opus' : 'adpcm', false);
    setSelectedChannels(1, false);
    setTargetLatency(110);
  }
  sendConfigUpdate();
}

function setSelectedChannels(ch, notifyServer) {
  state.channels = ch;
  document.querySelectorAll('#chanSeg .seg-btn').forEach((b) => {
    b.classList.toggle('active', Number(b.dataset.channels) === ch);
  });
  syncAudioSpecs();
  if (notifyServer) sendConfigUpdate();
}

async function detectOpusSupport() {
  const opusBtn = document.querySelector('#codecSeg .seg-btn[data-codec="opus"]');
  let supported = false;
  if (typeof AudioDecoder !== 'undefined' && typeof AudioDecoder.isConfigSupported === 'function') {
    try {
      const res = await AudioDecoder.isConfigSupported({
        codec: 'opus',
        sampleRate: 48000,
        numberOfChannels: 2,
      });
      supported = Boolean(res && res.supported);
    } catch {
      supported = false;
    }
  }
  state.opusSupported = supported;
  if (opusBtn) {
    opusBtn.disabled = !supported;
    if (supported) {
      opusBtn.title = 'Opus low-latency (~128 kbps stereo)';
      setSelectedCodec('opus', false);
    } else {
      opusBtn.title = 'Opus requires HTTPS + WebCodecs AudioDecoder';
    }
  }
}

function setSelectedCodec(codec, notifyServer) {
  state.codec = codec;
  document.querySelectorAll('#codecSeg .seg-btn').forEach((b) => {
    b.classList.toggle('active', b.dataset.codec === codec);
  });
  syncAudioSpecs();
  if (notifyServer) sendConfigUpdate();
}

function updateEngineBadge() {
  const canWorklet = Boolean(window.isSecureContext && window.AudioWorkletNode);
  el.httpHint.classList.toggle('hidden', canWorklet);
}

function totalDrops() {
  return state.seqDrops + state.workletDrops + state.decoderDrops;
}

function setPlaybackAudioSession() {
  try {
    if ('audioSession' in navigator && navigator.audioSession) {
      navigator.audioSession.type = 'playback';
    }
  } catch {
    // Ignore unsupported audioSession
  }
}

function createSilentWavUrl() {
  if (state.silentWavUrl) return state.silentWavUrl;
  // 1 second of 8 kHz 8-bit mono silence (0x80) in a standard 44-byte RIFF/WAVE header
  const samples = 8000;
  const buf = new ArrayBuffer(44 + samples);
  const view = new DataView(buf);
  const writeStr = (off, s) => {
    for (let i = 0; i < s.length; i++) view.setUint8(off + i, s.charCodeAt(i));
  };
  writeStr(0, 'RIFF');
  view.setUint32(4, 36 + samples, true);
  writeStr(8, 'WAVE');
  writeStr(12, 'fmt ');
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, 8000, true);
  view.setUint32(28, 8000, true);
  view.setUint16(32, 1, true);
  view.setUint16(34, 8, true);
  writeStr(36, 'data');
  view.setUint32(40, samples, true);
  new Uint8Array(buf, 44).fill(0x80);
  state.silentWavUrl = URL.createObjectURL(new Blob([buf], { type: 'audio/wav' }));
  return state.silentWavUrl;
}

function buildMediaArtwork() {
  if (state.artworkUrl) return state.artworkUrl;
  try {
    const c = document.createElement('canvas');
    c.width = 192;
    c.height = 192;
    const g = c.getContext('2d');
    g.fillStyle = '#0e1624';
    g.fillRect(0, 0, 192, 192);
    g.strokeStyle = '#38bdf8';
    g.lineWidth = 10;
    g.beginPath();
    g.arc(96, 96, 66, 0, Math.PI * 2);
    g.stroke();
    g.fillStyle = '#22c55e';
    const bars = [
      [56, 76, 12, 40],
      [78, 52, 12, 88],
      [100, 64, 12, 64],
      [122, 76, 12, 40],
    ];
    for (const [x, y, w, h] of bars) {
      g.fillRect(x, y, w, h);
    }
    state.artworkUrl = c.toDataURL('image/png');
  } catch {
    state.artworkUrl = null;
  }
  return state.artworkUrl;
}

function setupMediaSession() {
  if (!('mediaSession' in navigator)) return;
  const art = buildMediaArtwork();
  navigator.mediaSession.metadata = new MediaMetadata({
    title: 'PC System Audio',
    artist: el.deviceLabel.textContent || 'Pulsyx Host',
    album: 'Pulsyx • Tailscale',
    artwork: art ? [{ src: art, sizes: '192x192', type: 'image/png' }] : [],
  });
  navigator.mediaSession.playbackState = 'playing';

  const bindAction = (action, fn) => {
    try {
      navigator.mediaSession.setActionHandler(action, fn);
    } catch {
      // Action not supported on this browser
    }
  };
  bindAction('play', () => {
    if (!state.playing) startStreaming();
    else resumeBackgroundAudio();
  });
  bindAction('pause', () => {
    if (state.playing) stopStreaming();
  });
  bindAction('stop', () => {
    if (state.playing) stopStreaming();
  });
}

async function resumeBackgroundAudio() {
  if (!state.playing || !state.audioCtx) return;
  setPlaybackAudioSession();
  if (state.audioCtx.state === 'suspended' || state.audioCtx.state === 'interrupted') {
    try {
      await state.audioCtx.resume();
    } catch {
      // Will retry on next user gesture or visibility event
    }
  }
  if (state.usingMediaBridge && el.bgAudio && el.bgAudio.paused) {
    el.bgAudio.play().catch(() => {});
  } else if (!state.usingMediaBridge && el.keepaliveAudio && el.keepaliveAudio.paused) {
    el.keepaliveAudio.play().catch(() => {});
  }
}

async function activateBackgroundOutput() {
  if (state.usingMediaBridge && el.bgAudio) {
    try {
      el.bgAudio.muted = false;
      el.bgAudio.volume = 1.0;
      await el.bgAudio.play();
      return;
    } catch {
      // Fallback to direct AudioContext destination + silent keepalive WAV
      try {
        if (state.mediaStreamDest) state.gainNode.disconnect(state.mediaStreamDest);
      } catch {
        // Ignore disconnect
      }
      state.gainNode.connect(state.audioCtx.destination);
      state.usingMediaBridge = false;
    }
  }
  if (el.keepaliveAudio) {
    try {
      if (!el.keepaliveAudio.src) {
        el.keepaliveAudio.src = createSilentWavUrl();
      }
      el.keepaliveAudio.volume = 0.01;
      await el.keepaliveAudio.play();
    } catch {
      // Keepalive optional
    }
  }
}

async function initAudioContext() {
  setPlaybackAudioSession();
  if (!state.audioCtx) {
    const Ctx = window.AudioContext || window.webkitAudioContext;
    const isMobile = navigator.maxTouchPoints > 0;
    state.audioCtx = new Ctx({
      sampleRate: state.sampleRate,
      latencyHint: isMobile ? 'playback' : 'interactive',
    });
    state.audioCtx.addEventListener('statechange', () => {
      if (
        state.playing &&
        (state.audioCtx.state === 'suspended' || state.audioCtx.state === 'interrupted')
      ) {
        resumeBackgroundAudio();
      }
    });

    state.gainNode = state.audioCtx.createGain();
    state.gainNode.gain.value = state.muted ? 0 : Number(el.volumeSlider.value) / 100;

    if (
      typeof state.audioCtx.createMediaStreamDestination === 'function' &&
      el.bgAudio
    ) {
      state.mediaStreamDest = state.audioCtx.createMediaStreamDestination();
      // Keep the MediaStream track active even during DTX silence
      if (typeof ConstantSourceNode !== 'undefined') {
        state.keepaliveConst = new ConstantSourceNode(state.audioCtx, { offset: 0 });
        state.keepaliveConst.connect(state.mediaStreamDest);
        state.keepaliveConst.start();
      }
      state.gainNode.connect(state.mediaStreamDest);
      el.bgAudio.srcObject = state.mediaStreamDest.stream;
      state.usingMediaBridge = true;
    } else {
      state.gainNode.connect(state.audioCtx.destination);
      state.usingMediaBridge = false;
    }

    if (window.isSecureContext && state.audioCtx.audioWorklet) {
      await state.audioCtx.audioWorklet.addModule('/worklet.js');
      state.workletNode = new AudioWorkletNode(state.audioCtx, 'pulsyx-processor', {
        numberOfInputs: 0,
        numberOfOutputs: 1,
        outputChannelCount: [2],
      });
      state.workletNode.connect(state.gainNode);
      state.workletNode.port.postMessage({
        type: 'config',
        targetLatencyMs: state.targetLatencyMs,
      });
      state.workletNode.port.onmessage = (ev) => {
        const d = ev.data;
        if (d && d.type === 'telemetry') {
          state.bufferMs = d.bufferMs;
          state.workletDrops = (d.underruns || 0) + (d.overflows || 0);
          state.drops = totalDrops();
          state.rmsL = d.rmsL;
          state.rmsR = d.rmsR;
          if (d.waveform) state.waveform = d.waveform;
        }
      };
      state.usingWorklet = true;
    } else {
      state.fallbackPlayer = new FallbackAudioPlayer(
        state.audioCtx,
        state.gainNode,
        state.audioCtx.sampleRate
      );
      state.fallbackPlayer.setTargetLatencyMs(state.targetLatencyMs);
      state.usingWorklet = false;
    }
    if (!state.opusDecoder) {
      state.opusDecoder = new OpusWebCodecsDecoder(
        (left, right) => {
          if (state.usingWorklet && state.workletNode) {
            state.workletNode.port.postMessage(
              { type: 'pcm_f32', left, right },
              [left.buffer, right.buffer]
            );
          } else if (state.fallbackPlayer) {
            state.fallbackPlayer.ingestFloat32(left, right);
          }
        },
        () => {
          state.decoderDrops++;
          state.drops = totalDrops();
        }
      );
    }
  }

  if (state.audioCtx.state === 'suspended' || state.audioCtx.state === 'interrupted') {
    await state.audioCtx.resume();
  }
  await activateBackgroundOutput();
}

function buildWsUrl() {
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const params = new URLSearchParams({
    codec: state.codec,
    channels: String(state.channels),
  });
  return `${proto}//${location.host}/ws?${params.toString()}`;
}

function connectWebSocket() {
  if (!state.playing) return;
  clearTimeout(state.reconnectTimer);

  const ws = new WebSocket(buildWsUrl());
  ws.binaryType = 'arraybuffer';
  state.ws = ws;
  el.statusText.textContent = 'Connecting stream...';

  ws.onopen = () => {
    state.reconnectAttempts = 0;
    state.lastSeq = null;
    el.statusDot.className = 'pulse-dot live';
    el.statusText.textContent = 'Live audio streaming';

    clearInterval(state.pingTimer);
    state.pingTimer = setInterval(() => {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'ping', t: performance.now() }));
      }
    }, 2000);
    ws.send(JSON.stringify({ type: 'ping', t: performance.now() }));
  };

  ws.onmessage = (event) => {
    if (event.data instanceof ArrayBuffer) {
      const buf = event.data;
      state.bytesThisSecond += buf.byteLength;
      if (buf.byteLength >= 8) {
        const seq = new DataView(buf).getUint32(4, true);
        if (state.lastSeq !== null) {
          const diff = (seq - state.lastSeq) >>> 0;
          if (diff > 1 && diff < 0x80000000) {
            state.seqDrops += diff - 1;
            state.drops = totalDrops();
          }
        }
        state.lastSeq = seq;
      }

      if (buf.byteLength >= HEADER_LEN) {
        const u8 = new Uint8Array(buf);
        const payloadType = u8[2];
        const channels = u8[3];

        if (payloadType === PAYLOAD_SILENCE) {
          state.isSilent = true;
          if (state.opusDecoder) state.opusDecoder.reset();
        } else {
          state.isSilent = false;
        }

        if (payloadType === PAYLOAD_OPUS && state.opusDecoder && buf.byteLength > HEADER_LEN + 2) {
          const frameCount = new DataView(buf).getUint16(HEADER_LEN, true);
          const opusBytes = u8.subarray(HEADER_LEN + 2);
          if (state.opusDecoder.configure(channels)) {
            state.opusDecoder.decode(opusBytes, frameCount);
          }
          return;
        }
      }

      if (state.usingWorklet && state.workletNode) {
        state.workletNode.port.postMessage(buf, [buf]);
      } else if (state.fallbackPlayer) {
        state.fallbackPlayer.ingestPacket(buf);
      }
      return;
    }

    try {
      const msg = JSON.parse(event.data);
      if (msg.type === 'hello') {
        if (msg.deviceName) el.deviceLabel.textContent = msg.deviceName;
      } else if (msg.type === 'pong') {
        state.rttMs = Math.max(0, performance.now() - msg.t);
        if (msg.deviceName) el.deviceLabel.textContent = msg.deviceName;
      }
    } catch {
      // Ignore malformed control text
    }
  };

  ws.onclose = () => {
    clearInterval(state.pingTimer);
    if (!state.playing) return;
    el.statusDot.className = 'pulse-dot error';
    const delay = Math.min(5000, 400 * Math.pow(1.6, state.reconnectAttempts++));
    el.statusText.textContent = `Reconnecting in ${Math.round(delay)} ms...`;
    state.reconnectTimer = setTimeout(connectWebSocket, delay);
  };

  ws.onerror = () => {
    el.statusDot.className = 'pulse-dot error';
  };
}

async function startStreaming() {
  state.playing = true;
  state.seqDrops = 0;
  state.workletDrops = 0;
  state.decoderDrops = 0;
  state.drops = 0;
  el.playBtn.classList.add('active');
  el.playIcon.innerHTML =
    '<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor"><rect x="6" y="6" width="12" height="12" rx="2"/></svg>';
  el.playText.textContent = 'Stop Listening';

  try {
    await initAudioContext();
    if (state.workletNode) state.workletNode.port.postMessage({ type: 'reset' });
    if (state.fallbackPlayer) state.fallbackPlayer.reset();
    connectWebSocket();

    if ('wakeLock' in navigator) {
      try {
        state.wakeLock = await navigator.wakeLock.request('screen');
      } catch {
        // WakeLock optional
      }
    }

    setupMediaSession();
    startVisualLoop();
  } catch (err) {
    el.statusText.textContent = `Audio init failed: ${err.message}`;
    stopStreaming();
  }
}

function stopStreaming() {
  state.playing = false;
  clearTimeout(state.reconnectTimer);
  clearInterval(state.pingTimer);
  if (state.ws) {
    state.ws.close();
    state.ws = null;
  }
  if (state.opusDecoder) {
    state.opusDecoder.reset();
  }
  if (el.bgAudio && !el.bgAudio.paused) {
    el.bgAudio.pause();
  }
  if (el.keepaliveAudio && !el.keepaliveAudio.paused) {
    el.keepaliveAudio.pause();
  }
  if (state.audioCtx && state.audioCtx.state === 'running') {
    state.audioCtx.suspend().catch(() => {});
  }
  if ('mediaSession' in navigator) {
    navigator.mediaSession.playbackState = 'paused';
  }
  if (state.wakeLock) {
    state.wakeLock.release().catch(() => {});
    state.wakeLock = null;
  }
  state.rmsL = 0;
  state.rmsR = 0;
  state.peakL = 0;
  state.peakR = 0;
  state.isSilent = false;
  state.wasSilent = true;
  state.history.fill(0);
  state.onsetFlags.fill(0);
  el.playBtn.classList.remove('active');
  el.playIcon.innerHTML =
    '<svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor"><path d="M8 5.14v14l11-7-11-7z"/></svg>';
  el.playText.textContent = 'Listen';
  el.statusDot.className = 'pulse-dot';
  el.statusText.textContent = 'Ready to listen';
  stopVisualLoop();
  drawVisualsFrame();
}

function sendConfigUpdate() {
  if (state.ws && state.ws.readyState === WebSocket.OPEN) {
    state.ws.send(
      JSON.stringify({
        type: 'config',
        codec: state.codec,
        channels: state.channels,
      })
    );
  }
}

function updateSliderTrack(slider) {
  if (!slider) return;
  const min = Number(slider.min || 0);
  const max = Number(slider.max || 100);
  const val = Number(slider.value || 0);
  const pct = max > min ? ((val - min) / (max - min)) * 100 : 0;
  slider.style.setProperty('--val', `${pct.toFixed(1)}%`);
}

function setTargetLatency(ms) {
  state.targetLatencyMs = ms;
  el.latencySlider.value = String(ms);
  updateSliderTrack(el.latencySlider);
  el.latencyVal.textContent = `${ms} ms`;
  syncAudioSpecs();
  document.querySelectorAll('.preset-row .chip').forEach((b) => {
    b.classList.toggle('active', Number(b.dataset.latency) === ms);
  });
  if (state.workletNode) {
    state.workletNode.port.postMessage({ type: 'config', targetLatencyMs: ms });
  }
  if (state.fallbackPlayer) {
    state.fallbackPlayer.setTargetLatencyMs(ms);
  }
}

function startVisualLoop() {
  if (state.rafId !== null || !state.playing || document.hidden) return;
  const tick = () => {
    state.rafId = null;
    if (!state.playing || document.hidden) return;
    drawVisualsFrame();
    state.rafId = requestAnimationFrame(tick);
  };
  state.rafId = requestAnimationFrame(tick);
}

function stopVisualLoop() {
  if (state.rafId !== null) {
    cancelAnimationFrame(state.rafId);
    state.rafId = null;
  }
}

function drawVisualsFrame() {
  if (!state.usingWorklet && state.fallbackPlayer && state.playing) {
    const t = state.fallbackPlayer.getTelemetry();
    state.bufferMs = t.bufferMs;
    state.workletDrops = t.drops || 0;
    state.drops = totalDrops();
    state.rmsL = t.rmsL;
    state.rmsR = t.rmsR;
    state.waveform = t.waveform;
  }

  const ctx2d = el.waveCanvas.getContext('2d');
  const dpr = window.devicePixelRatio || 1;
  const cssW = state.canvasW || 720;
  const cssH = state.canvasH || 164;
  const targetW = Math.round(cssW * dpr);
  const targetH = Math.round(cssH * dpr);
  if (el.waveCanvas.width !== targetW || el.waveCanvas.height !== targetH) {
    el.waveCanvas.width = targetW;
    el.waveCanvas.height = targetH;
  }

  const nowMs = performance.now();
  const energy = Math.min(1, Math.max(state.rmsL, state.rmsR) * 2.2);
  state.peakL = Math.max(state.peakL * 0.96, Math.min(1, state.rmsL * 2.4));
  state.peakR = Math.max(state.peakR * 0.96, Math.min(1, state.rmsR * 2.4));

  if (state.playing && nowMs - state.lastHistoryPush >= 62) {
    state.lastHistoryPush = nowMs;
    state.history.copyWithin(0, 1);
    state.onsetFlags.copyWithin(0, 1);
    const val = state.isSilent ? 0.03 : Math.max(0.06, energy);
    state.history[63] = val;
    const woke = !state.isSilent && state.wasSilent && energy > 0.04;
    state.onsetFlags[63] = woke ? 1 : 0;
    state.wasSilent = state.isSilent || energy <= 0.02;
  }

  const w = el.waveCanvas.width;
  const h = el.waveCanvas.height;
  ctx2d.clearRect(0, 0, w, h);

  const isDark = document.documentElement.classList.contains('dark');
  const gridCol = isDark ? '#2c2c28' : '#d4d0c5';
  const axisCol = isDark ? '#3e3e38' : '#b8b3a6';
  const labelCol = isDark ? '#9e998e' : '#5c5951';
  const idleBarCol = isDark ? '#2c2c28' : '#dcd8ce';
  const vermilion = '#c9331a';
  const liveGreen = isDark ? '#2d8f58' : '#217644';
  const silentAmber = isDark ? '#c47e24' : '#9c5616';

  const padTop = 18 * dpr;
  const padBottom = 18 * dpr;
  const plotH = Math.max(40, h - padTop - padBottom);
  const midY = padTop + plotH / 2;

  const splitX = Math.round(w * 0.74);
  const timelineW = Math.max(80, splitX - 16 * dpr);
  const meterX0 = splitX + 16 * dpr;
  const meterW = Math.max(48, w - meterX0 - 4 * dpr);

  // Timeline gridlines (-4s, -2s, NOW)
  ctx2d.font = `600 ${Math.round(11 * dpr)}px ui-monospace, Menlo, Consolas, monospace`;
  ctx2d.textBaseline = 'top';
  const marks = [
    [0, '-4s', 'left'],
    [0.5, '-2s', 'center'],
    [1, 'NOW', 'right'],
  ];
  for (const [frac, text, align] of marks) {
    const gx = Math.round(4 * dpr + frac * (timelineW - 8 * dpr));
    ctx2d.strokeStyle = gridCol;
    ctx2d.lineWidth = Math.max(1, dpr);
    ctx2d.beginPath();
    ctx2d.moveTo(gx, padTop);
    ctx2d.lineTo(gx, padTop + plotH);
    ctx2d.stroke();

    ctx2d.fillStyle = labelCol;
    ctx2d.textAlign = align;
    ctx2d.fillText(text, gx, h - 14 * dpr);
  }

  // Zero-axis rule
  ctx2d.strokeStyle = axisCol;
  ctx2d.lineWidth = Math.max(1, dpr);
  ctx2d.beginPath();
  ctx2d.moveTo(4 * dpr, midY);
  ctx2d.lineTo(timelineW, midY);
  ctx2d.stroke();

  // 64-bar 4-second history
  const bars = 64;
  const step = (timelineW - 8 * dpr) / bars;
  const barW = Math.max(2 * dpr, step * 0.56);
  const maxHalfH = plotH * 0.44;
  for (let i = 0; i < bars; i++) {
    const x = Math.round(4 * dpr + i * step + (step - barW) * 0.5);
    const v = state.playing ? state.history[i] : 0.06;
    const halfH = Math.max(2 * dpr, v * maxHalfH);
    ctx2d.fillStyle = !state.playing
      ? idleBarCol
      : state.onsetFlags[i]
        ? vermilion
        : state.isSilent && i > 56
          ? silentAmber
          : liveGreen;
    ctx2d.fillRect(x, Math.round(midY - halfH), Math.round(barW), Math.round(halfH * 2));
    if (state.playing && state.onsetFlags[i]) {
      ctx2d.fillStyle = vermilion;
      ctx2d.fillRect(x, padTop - 4 * dpr, Math.round(barW), Math.round(3 * dpr));
    }
  }

  // Divider rule between Timeline & Stereo L/R Peak Meters
  ctx2d.strokeStyle = gridCol;
  ctx2d.lineWidth = Math.max(1, dpr);
  ctx2d.beginPath();
  ctx2d.moveTo(splitX, 4 * dpr);
  ctx2d.lineTo(splitX, h - 4 * dpr);
  ctx2d.stroke();

  // Instant Stereo L / R Vertical Peak Columns
  const colGap = 10 * dpr;
  const colW = Math.min(28 * dpr, Math.floor((meterW - colGap) / 2));
  const totalColsW = colW * 2 + colGap;
  const colsStartX = meterX0 + Math.max(0, (meterW - totalColsW) / 2);
  const channels = [
    ['L', Math.min(1, state.rmsL * 2.4), state.peakL],
    ['R', Math.min(1, state.rmsR * 2.4), state.peakR],
  ];

  ctx2d.textAlign = 'center';
  for (let c = 0; c < 2; c++) {
    const [lbl, lvl, pk] = channels[c];
    const cx = Math.round(colsStartX + c * (colW + colGap));
    ctx2d.fillStyle = isDark ? '#161614' : '#eae7df';
    ctx2d.fillRect(cx, padTop, colW, plotH);
    ctx2d.strokeStyle = gridCol;
    ctx2d.strokeRect(cx, padTop, colW, plotH);

    const fillH = state.playing ? Math.round(lvl * plotH) : Math.round(3 * dpr);
    ctx2d.fillStyle = !state.playing ? idleBarCol : lvl > 0.85 ? vermilion : liveGreen;
    ctx2d.fillRect(cx + 2 * dpr, padTop + plotH - fillH, Math.max(2, colW - 4 * dpr), fillH);

    if (state.playing && pk > 0.04) {
      const py = Math.round(padTop + plotH - pk * plotH);
      ctx2d.fillStyle = isDark ? '#b8b3a8' : '#4a4842';
      ctx2d.fillRect(cx, Math.max(padTop, py - 2 * dpr), colW, Math.round(2.5 * dpr));
    }

    ctx2d.fillStyle = labelCol;
    ctx2d.fillText(lbl, cx + colW / 2, h - 14 * dpr);
  }
}

el.playBtn.addEventListener('click', () => {
  if (state.playing) stopStreaming();
  else startStreaming();
});

el.latencySlider.addEventListener('input', (e) => {
  setTargetLatency(Number(e.target.value));
});

document.querySelectorAll('.preset-row .chip').forEach((btn) => {
  btn.addEventListener('click', () => setTargetLatency(Number(btn.dataset.latency)));
});

document.querySelectorAll('#codecSeg .seg-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    if (btn.disabled) return;
    setSelectedCodec(btn.dataset.codec, true);
  });
});

document.querySelectorAll('#chanSeg .seg-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    setSelectedChannels(Number(btn.dataset.channels), true);
  });
});

document.querySelectorAll('#profileTabs .profile-btn').forEach((btn) => {
  btn.addEventListener('click', () => applyProfile(btn.dataset.profile));
});

el.themeBtn.addEventListener('click', () => {
  const isDark = document.documentElement.classList.contains('dark');
  applyTheme(isDark ? 'light' : 'dark');
});

el.tuneBtn.addEventListener('click', () => openSettingsSheet(true));
el.closeSheetBtn.addEventListener('click', () => openSettingsSheet(false));
el.sheetBackdrop.addEventListener('click', () => openSettingsSheet(false));

el.volumeSlider.addEventListener('input', (e) => {
  const val = Number(e.target.value);
  updateSliderTrack(e.target);
  el.volumeVal.textContent = `${val}%`;
  if (state.gainNode && !state.muted) {
    state.gainNode.gain.value = val / 100;
  }
});

el.muteBtn.addEventListener('click', () => {
  state.muted = !state.muted;
  el.muteBtn.classList.toggle('active', state.muted);
  if (el.muteIcon) {
    el.muteIcon.innerHTML = state.muted
      ? '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/>'
      : '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>';
  }
  if (state.gainNode) {
    state.gainNode.gain.value = state.muted ? 0 : Number(el.volumeSlider.value) / 100;
  }
});

setInterval(() => {
  const kbps = Math.round((state.bytesThisSecond * 8) / 1000);
  state.bytesThisSecond = 0;

  if (state.playing) {
    if (!state.usingWorklet && state.fallbackPlayer) {
      state.workletDrops = state.fallbackPlayer.drops || 0;
    }
    state.drops = totalDrops();
    const totalMs = Math.round(state.rttMs / 2 + state.bufferMs + state.frameMs);
    if (state.ws && state.ws.readyState === WebSocket.OPEN) {
      state.ws.send(
        JSON.stringify({
          type: 'stats',
          latencyMs: totalMs,
          rttMs: Math.round(state.rttMs),
          bufferMs: Math.round(state.bufferMs),
          bitrateKbps: kbps,
          drops: state.drops,
        })
      );
    }
    if (state.isSilent) {
      el.statusDot.className = 'pulse-dot silent';
      el.statusText.textContent = 'Silent';
    } else {
      el.statusDot.className = 'pulse-dot live';
      el.statusText.textContent = 'Live';
    }
  }
}, 1000);

document.addEventListener('visibilitychange', async () => {
  if (!state.playing) return;
  if (document.hidden) {
    stopVisualLoop();
    return;
  }
  await resumeBackgroundAudio();
  startVisualLoop();
  if ('wakeLock' in navigator && !state.wakeLock) {
    try {
      state.wakeLock = await navigator.wakeLock.request('screen');
    } catch {
      // WakeLock optional
    }
  }
  if (!state.ws || state.ws.readyState === WebSocket.CLOSED) {
    connectWebSocket();
  }
});

function measureCanvas() {
  if (!el.waveCanvas) return;
  const w = el.waveCanvas.clientWidth;
  const h = el.waveCanvas.clientHeight;
  if (w > 0 && h > 0) {
    state.canvasW = w;
    state.canvasH = h;
  }
}

if (typeof ResizeObserver !== 'undefined' && el.waveCanvas) {
  new ResizeObserver(() => {
    measureCanvas();
    if (!state.playing) drawVisualsFrame();
  }).observe(el.waveCanvas);
} else {
  window.addEventListener('resize', () => {
    measureCanvas();
    if (!state.playing) drawVisualsFrame();
  });
}

initTheme();
updateEngineBadge();
syncAudioSpecs();
updateSliderTrack(el.latencySlider);
updateSliderTrack(el.volumeSlider);
detectOpusSupport();
fetchHostInfo();
measureCanvas();
drawVisualsFrame();
