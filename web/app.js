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
    this.adaptive = true;
    this.minTargetSec = 0.04;
    this.maxTargetSec = 0.5;
    this.effectiveTargetSec = 0.04;
    this.lastUnderrunAt = 0;
    this.recentUnderruns = 0;
    this.underrunCooldownMs = 4000;
    this.lastPacketAt = 0;
    this.jitterPeakMs = 0;
    this.maxGapMs = 0;
    this.waveData = new Float32Array(128);
    this.underruns = 0;
    this.overflows = 0;
    this.drops = 0;
  }

  setConfig(opts) {
    if (opts && typeof opts.adaptive === 'boolean') {
      this.adaptive = opts.adaptive;
    }
    const rawMs = opts && (opts.minTargetMs !== undefined ? opts.minTargetMs : opts.targetLatencyMs);
    if (rawMs !== undefined) {
      this.minTargetSec = Math.max(0.01, Math.min(0.4, Number(rawMs) / 1000));
    }
    if (opts && opts.maxTargetMs !== undefined) {
      this.maxTargetSec = Math.max(
        this.minTargetSec,
        Math.min(0.6, Number(opts.maxTargetMs) / 1000)
      );
    }
    if (!this.adaptive) {
      this.effectiveTargetSec = this.minTargetSec;
    } else {
      this.effectiveTargetSec = Math.max(
        this.minTargetSec,
        Math.min(this.maxTargetSec, this.effectiveTargetSec)
      );
    }
  }

  setTargetLatencyMs(ms) {
    this.setConfig({ minTargetMs: ms });
  }

  reset() {
    this.nextPlayTime = 0;
    this.effectiveTargetSec = this.minTargetSec;
    this.lastUnderrunAt = 0;
    this.recentUnderruns = 0;
    this.underrunCooldownMs = 4000;
    this.lastPacketAt = 0;
    this.jitterPeakMs = 0;
    this.maxGapMs = 0;
    this.underruns = 0;
    this.overflows = 0;
    this.drops = 0;
  }

  markSilence() {
    this.lastPacketAt = 0;
    this.nextPlayTime = 0;
  }

  ingestPacket(buffer) {
    const pkt = decodePacket(buffer);
    if (!pkt) return;
    if (pkt.isSilence) {
      this.markSilence();
      return;
    }
    if (!pkt.left) return;
    this.ingestFloat32(pkt.left, pkt.right);
  }

  ingestFloat32(left, right) {
    const frames = left.length;
    if (frames === 0) return;

    const nowMs = performance.now();
    const pktMs = (frames / this.sampleRate) * 1000;
    if (this.lastPacketAt > 0) {
      const deltaMs = Math.max(0, nowMs - this.lastPacketAt);
      const delaySpikeMs = Math.max(0, deltaMs - pktMs);
      if (deltaMs > this.maxGapMs) this.maxGapMs = deltaMs;
      const maxJitterMs = Math.max(40, (this.maxTargetSec - this.minTargetSec) * 1000);
      if (delaySpikeMs > this.jitterPeakMs) {
        const stepped = Math.min(delaySpikeMs, this.jitterPeakMs + 60);
        this.jitterPeakMs = Math.min(maxJitterMs, this.jitterPeakMs * 0.45 + stepped * 0.55);
      } else {
        this.jitterPeakMs = Math.max(0, this.jitterPeakMs - (pktMs / 1000) * 14.0);
      }
    }
    this.lastPacketAt = nowMs;

    if (this.adaptive) {
      const desiredSec = Math.min(
        this.maxTargetSec,
        Math.max(this.minTargetSec, this.minTargetSec + (this.jitterPeakMs * 1.25) / 1000)
      );
      if (desiredSec > this.effectiveTargetSec) {
        this.effectiveTargetSec = this.effectiveTargetSec * 0.65 + desiredSec * 0.35;
      } else {
        const cleanMs = nowMs - this.lastUnderrunAt;
        if (cleanMs >= this.underrunCooldownMs) {
          if (cleanMs >= 30000) {
            this.recentUnderruns = 0;
            this.underrunCooldownMs = 4000;
          }
          const decaySecPerSec = cleanMs >= 30000 ? 0.012 : 0.005;
          this.effectiveTargetSec = Math.max(
            desiredSec,
            this.effectiveTargetSec - (pktMs / 1000) * decaySecPerSec
          );
        }
      }
    }

    const audioBuf = this.ctx.createBuffer(2, frames, this.sampleRate);
    audioBuf.copyToChannel(left, 0);
    audioBuf.copyToChannel(right || left, 1);

    const now = this.ctx.currentTime;
    if (this.nextPlayTime < now) {
      if (this.nextPlayTime > 0) {
        this.underruns++;
        this.drops++;
        this.recentUnderruns =
          nowMs - this.lastUnderrunAt <= 30000 ? Math.min(6, this.recentUnderruns + 1) : 1;
        this.lastUnderrunAt = nowMs;
        this.underrunCooldownMs = Math.min(20000, 4000 + (this.recentUnderruns - 1) * 4000);
        if (this.adaptive) {
          const bumpSec = Math.min(0.05, Math.max(0.015, this.effectiveTargetSec * 0.25));
          this.effectiveTargetSec = Math.min(
            this.maxTargetSec,
            Math.max(this.minTargetSec, this.effectiveTargetSec + bumpSec)
          );
        }
      }
      this.nextPlayTime = now + this.effectiveTargetSec;
    }

    const queuedSec = this.nextPlayTime - now;
    const maxExcess = Math.max(0.16, this.effectiveTargetSec * 1.5);
    if (queuedSec > this.effectiveTargetSec + maxExcess) {
      this.overflows++;
      this.drops++;
      this.nextPlayTime = now + this.effectiveTargetSec + 0.015;
    }

    const err = queuedSec - this.effectiveTargetSec;
    const rate = 1.0 + Math.max(-0.015, Math.min(0.025, err * 0.12));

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
    const maxGap = Math.round(this.maxGapMs);
    this.maxGapMs = 0;
    return {
      bufferMs: queuedMs,
      drops: this.drops,
      underruns: this.underruns,
      overflows: this.overflows,
      effectiveTargetMs: Math.round(this.effectiveTargetSec * 1000),
      jitterPeakMs: Math.round(this.jitterPeakMs),
      maxArrivalGapMs: maxGap,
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
    this.epoch = 0;
    this.chunkEpochs = [];
  }

  markSilence() {
    this.epoch++;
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
    this.chunkEpochs.length = 0;
    this.decoder = new AudioDecoder({
      output: (audioData) => this.handleOutput(audioData),
      error: (err) => {
        console.warn('Opus AudioDecoder error:', err);
        this.close();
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
    if (typeof this.decoder.decodeQueueSize === 'number' && this.decoder.decodeQueueSize > 64) {
      if (this.onError) this.onError(new Error('decodeQueueSize overflow'));
      return;
    }
    const durationUs = Math.round((frameCount / 48000) * 1_000_000);
    const chunk = new EncodedAudioChunk({
      type: 'key',
      timestamp: this.tsUs,
      duration: durationUs,
      data: opusBytes,
    });
    this.tsUs += durationUs;
    this.chunkEpochs.push(this.epoch);
    this.decoder.decode(chunk);
  }

  handleOutput(audioData) {
    try {
      const chunkEpoch = this.chunkEpochs.length > 0 ? this.chunkEpochs.shift() : this.epoch;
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
      this.onDecoded(left, right, chunkEpoch !== this.epoch);
    } finally {
      audioData.close();
    }
  }

  reset() {
    this.close();
  }

  close() {
    this.chunkEpochs.length = 0;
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
  latencyLabel: document.getElementById('latencyLabel'),
  latencySlider: document.getElementById('latencySlider'),
  latencyVal: document.getElementById('latencyVal'),
  volumeSlider: document.getElementById('volumeSlider'),
  volumeVal: document.getElementById('volumeVal'),
  muteBtn: document.getElementById('muteBtn'),
  controlsBand: document.getElementById('controlsBand'),
  profileCell: document.getElementById('profileCell'),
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
  transportGroup: document.getElementById('transportGroup'),
  bitrateGroup: document.getElementById('bitrateGroup'),
  opusFrameGroup: document.getElementById('opusFrameGroup'),
  redGroup: document.getElementById('redGroup'),
  latencyGroup: document.getElementById('latencyGroup'),
  muteIcon: document.getElementById('muteIcon'),
  specFormat: document.getElementById('specFormat'),
  specCodec: document.getElementById('specCodec'),
  specBuffer: document.getElementById('specBuffer'),
};

const AUDIO_PREFS_KEY = 'pulsyx-audio-prefs';
const IS_USB_HOST = /^172\.20\.10\.\d+$/.test(location.hostname);

const state = {
  playing: false,
  volume: 100,
  muted: false,
  volumeSendTimer: null,
  lastVolumeSentAt: 0,
  usbMode: IS_USB_HOST,
  lanMode: false,
  localHttpsUrl: null,
  hasLocalCert: false,
  serverWebRtc: !IS_USB_HOST,
  profile: IS_USB_HOST ? 'studio' : 'balanced',
  transportPref: 'webrtc',
  activeTransport: 'ws',
  codec: IS_USB_HOST
    ? 'pcm16'
    : window.RTCPeerConnection && window.isSecureContext
      ? 'opus'
      : 'adpcm',
  userSelectedCodec: false,
  opusSupported: false,
  webCodecsOpusSupported: false,
  opusDetectPromise: null,
  opusBitrate: 128000,
  opusFrameMs: 10,
  webrtcRed: true,
  channels: 2,
  adaptiveBuffer: true,
  targetLatencyMs: IS_USB_HOST ? 25 : 0,
  effectiveTargetMs: IS_USB_HOST ? 25 : 0,
  neteqTargetMs: 0,
  neteqMinMs: 0,
  wsPipelineReady: false,
  jitterPeakMs: 0,
  maxArrivalGapThisSec: 0,
  sampleRate: 48000,
  frameMs: 10,
  ws: null,
  pc: null,
  dc: null,
  webrtcMode: null,
  webrtcStream: null,
  webrtcSource: null,
  webrtcAnalyser: null,
  webrtcWaveData: new Float32Array(128),
  webrtcFallbackTimer: null,
  webrtcPrevStats: null,
  webrtcKbps: 0,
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
  reconnects: 0,
  lastPacketAt: 0,
  connectedAt: 0,
  probePending: false,
  handoffDeadline: 0,
  bytesThisSecond: 0,
  lastSeq: null,
  seqDrops: 0,
  underruns: 0,
  overflows: 0,
  workletDrops: 0,
  decoderDrops: 0,
  lastDecoderErrLogAt: 0,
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

function getNetType() {
  const conn = navigator.connection || navigator.mozConnection || navigator.webkitConnection;
  if (!conn) return 'unknown';
  const parts = [];
  if (conn.type && conn.type !== 'unknown') parts.push(conn.type);
  if (conn.effectiveType) parts.push(conn.effectiveType);
  return parts.length > 0 ? parts.join(' ') : 'unknown';
}

function saveAudioPrefs() {
  try {
    localStorage.setItem(
      AUDIO_PREFS_KEY,
      JSON.stringify({
        profile: state.profile,
        transportPref: state.transportPref,
        codec: state.codec,
        userSelectedCodec: state.userSelectedCodec,
        opusBitrate: state.opusBitrate,
        opusFrameMs: state.opusFrameMs,
        webrtcRed: state.webrtcRed,
        channels: state.channels,
        adaptiveBuffer: true,
        targetLatencyMs: state.targetLatencyMs,
      })
    );
  } catch {
    // Ignore storage errors
  }
}

function loadAudioPrefs() {
  try {
    const raw = localStorage.getItem(AUDIO_PREFS_KEY);
    if (!raw) return;
    const p = JSON.parse(raw);
    if (p.profile === 'studio' || p.profile === 'balanced' || p.profile === 'custom') {
      state.profile = p.profile;
    } else if (p.profile === 'saver') {
      state.profile = 'balanced';
    }
    if (p.transportPref === 'ws') {
      state.transportPref = 'ws';
    } else if (
      p.transportPref === 'auto' ||
      p.transportPref === 'udp-fast' ||
      p.transportPref === 'udp-neteq' ||
      p.transportPref === 'webrtc'
    ) {
      state.transportPref = 'webrtc';
    }
    if (p.codec === 'opus' || p.codec === 'pcm16' || p.codec === 'adpcm') {
      state.codec = p.codec;
      state.userSelectedCodec = Boolean(p.userSelectedCodec);
    }
    if ([64000, 128000, 192000, 256000].includes(Number(p.opusBitrate))) {
      state.opusBitrate = Number(p.opusBitrate);
    }
    if ([10, 20].includes(Number(p.opusFrameMs))) {
      state.opusFrameMs = Number(p.opusFrameMs);
    }
    if (typeof p.webrtcRed === 'boolean') {
      state.webrtcRed = p.webrtcRed;
    }
    if (p.channels === 1 || p.channels === 2) {
      state.channels = p.channels;
    }
    state.adaptiveBuffer = true;
    if (Number.isFinite(Number(p.targetLatencyMs))) {
      const minMs = desiredWebRtcMode() === 'media' ? 0 : state.usbMode ? 10 : 20;
      state.targetLatencyMs = Math.max(minMs, Math.min(400, Number(p.targetLatencyMs)));
      state.effectiveTargetMs = state.targetLatencyMs;
    }
    if (state.usbMode) {
      applyUsbImplicitProfile();
    }
  } catch {
    // Ignore malformed saved prefs
  }
}

function applyUsbImplicitProfile() {
  if (!state.usbMode) return;
  if (state.profile !== 'custom') {
    state.profile = 'studio';
    state.codec = 'pcm16';
    state.channels = 2;
    state.targetLatencyMs = 25;
    state.effectiveTargetMs = 25;
  } else if (!state.userSelectedCodec || state.codec === 'opus') {
    state.codec = 'pcm16';
  }
}

function desiredWebRtcMode() {
  if (
    !state.usbMode &&
    state.serverWebRtc &&
    window.RTCPeerConnection &&
    window.isSecureContext &&
    state.transportPref !== 'ws' &&
    state.codec === 'opus'
  ) {
    return 'media';
  }
  return null;
}

function canUseWebRtc() {
  return Boolean(desiredWebRtcMode());
}

function syncSettingsControls() {
  const rtcCapable = Boolean(
    !state.usbMode && state.serverWebRtc && window.RTCPeerConnection && window.isSecureContext
  );
  if (el.transportGroup) {
    el.transportGroup.classList.toggle('hidden', state.usbMode || !state.serverWebRtc);
  }
  if (el.profileCell) {
    el.profileCell.classList.toggle('hidden', state.usbMode);
  }
  if (el.controlsBand) {
    el.controlsBand.classList.toggle('usb-single-col', state.usbMode);
    el.controlsBand.setAttribute(
      'aria-label',
      state.usbMode ? 'Volume' : 'Volume and listening profiles'
    );
  }
  document.querySelectorAll('#transportSeg .seg-btn').forEach((b) => {
    if (b.dataset.transport === 'webrtc') {
      b.disabled = !rtcCapable;
    }
    b.classList.toggle('active', b.dataset.transport === state.transportPref);
  });
  document.querySelectorAll('#profileTabs .profile-btn').forEach((b) => {
    b.classList.toggle('active', b.dataset.profile === state.profile);
  });
  document.querySelectorAll('#codecSeg .seg-btn').forEach((b) => {
    b.classList.toggle('active', b.dataset.codec === state.codec);
  });
  const isOpus = state.codec === 'opus';
  const usingNetEq = state.activeTransport === 'webrtc' || desiredWebRtcMode() === 'media';
  if (el.bitrateGroup) el.bitrateGroup.classList.toggle('hidden', !isOpus);
  if (el.opusFrameGroup) el.opusFrameGroup.classList.toggle('hidden', !isOpus);
  if (el.redGroup) {
    el.redGroup.classList.toggle('hidden', !isOpus);
    el.redGroup.classList.toggle('is-dimmed', !usingNetEq);
  }
  document.querySelectorAll('#bitrateSeg .seg-btn').forEach((b) => {
    b.disabled = !isOpus;
    b.classList.toggle('active', Number(b.dataset.bitrate) === state.opusBitrate);
  });
  document.querySelectorAll('#opusFrameSeg .seg-btn').forEach((b) => {
    b.disabled = !isOpus;
    b.classList.toggle('active', Number(b.dataset.opusFrame) === state.opusFrameMs);
  });
  document.querySelectorAll('#redSeg .seg-btn').forEach((b) => {
    b.disabled = !usingNetEq;
    b.classList.toggle('active', (b.dataset.red === 'true') === state.webrtcRed);
  });
  document.querySelectorAll('#chanSeg .seg-btn').forEach((b) => {
    b.classList.toggle('active', Number(b.dataset.channels) === state.channels);
  });
  if (el.latencyGroup) el.latencyGroup.classList.remove('is-dimmed');
  if (el.latencyLabel) {
    el.latencyLabel.textContent = usingNetEq ? 'NetEQ Target Buffer' : 'Min Jitter Buffer';
  }
  const minSliderMs = usingNetEq ? 0 : state.usbMode ? 10 : 20;
  if (state.targetLatencyMs < minSliderMs) {
    state.targetLatencyMs = minSliderMs;
  }
  el.latencySlider.min = String(minSliderMs);
  el.latencySlider.value = String(state.targetLatencyMs);
  updateSliderTrack(el.latencySlider);
  const presets = usingNetEq
    ? [
        [0, 'Min (0 ms)'],
        [25, '25 ms'],
        [80, '80 ms'],
      ]
    : state.usbMode
      ? [
          [15, '15 ms'],
          [25, '25 ms'],
          [50, '50 ms'],
        ]
      : [
          [30, '30 ms'],
          [50, '50 ms'],
          [120, '120 ms'],
        ];
  const chips = document.querySelectorAll('.preset-row .chip');
  chips.forEach((b, idx) => {
    if (presets[idx]) {
      b.dataset.latency = String(presets[idx][0]);
      b.textContent = presets[idx][1];
    }
    b.classList.toggle('active', Number(b.dataset.latency) === state.targetLatencyMs);
  });
  syncLatencyReadout();
}

function syncLatencyReadout() {
  if (!el.latencyVal) return;
  const eff = Math.round(state.effectiveTargetMs);
  if (state.targetLatencyMs === 0) {
    el.latencyVal.textContent = '0 ms (Min)';
  } else if (
    state.activeTransport !== 'webrtc' &&
    state.playing &&
    eff > state.targetLatencyMs + 3
  ) {
    el.latencyVal.textContent = `${state.targetLatencyMs} ms → ${eff} ms`;
  } else {
    el.latencyVal.textContent = `${state.targetLatencyMs} ms`;
  }
}

function syncAudioSpecs() {
  if (el.specFormat) {
    const khz = Math.round((state.sampleRate / 1000) * 10) / 10;
    const ch = state.channels === 2 ? 'Stereo' : 'Mono';
    el.specFormat.textContent = `${khz} kHz · ${ch}`;
  }
  if (el.specCodec) {
    const isUdp = state.activeTransport === 'webrtc' || state.activeTransport === 'webrtc-dc';
    if (state.codec === 'opus') {
      const k = Math.round(state.opusBitrate / 1000);
      el.specCodec.textContent = isUdp ? `Opus · ${k}k · UDP` : `Opus · ${k}k`;
    } else {
      const names = { pcm16: 'PCM16', adpcm: 'ADPCM' };
      const label = names[state.codec] || state.codec.toUpperCase();
      el.specCodec.textContent = isUdp ? `${label} · UDP` : label;
    }
  }
  if (el.specBuffer) {
    if (state.activeTransport === 'webrtc') {
      el.specBuffer.textContent = `NetEQ · ${Math.round(state.bufferMs)} ms`;
    } else {
      const shownMs = Math.round(state.playing ? state.effectiveTargetMs : state.targetLatencyMs);
      el.specBuffer.textContent = `Auto · ${shownMs} ms`;
    }
  }
  syncLatencyReadout();
}

async function fetchHostInfo() {
  try {
    const res = await fetch('/api/info', { cache: 'no-store' });
    if (!res.ok) return;
    const info = await res.json();
    state.sampleRate = info.sampleRate || 48000;
    state.frameMs = info.frameMs || 10;
    state.usbMode = Boolean(info.usbMode) || IS_USB_HOST;
    state.lanMode = Boolean(info.lanMode) && !state.usbMode;
    state.localHttpsUrl = typeof info.localHttpsUrl === 'string' ? info.localHttpsUrl : null;
    state.hasLocalCert = Boolean(info.hasLocalCert);
    state.serverWebRtc =
      info.webrtc !== false && !state.usbMode && (!state.lanMode || window.isSecureContext);
    el.deviceLabel.textContent = info.deviceName || 'Windows System Audio';
    if (!state.playing && typeof info.volume === 'number') {
      applyRemoteVolume(info.volume, Boolean(info.muted));
    }
    if (state.usbMode) {
      if (!state.playing) {
        applyUsbImplicitProfile();
      } else if (!state.userSelectedCodec || state.codec === 'opus') {
        state.codec = 'pcm16';
      }
    } else if (state.lanMode && !window.isSecureContext && state.codec === 'opus') {
      state.codec = 'adpcm';
    }
    updateEngineBadge();
    syncSettingsControls();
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
  state.profile = profile === 'studio' ? 'studio' : 'balanced';
  state.userSelectedCodec = false;
  if (state.profile === 'studio') {
    setSelectedCodec('pcm16', false);
    setSelectedChannels(2, false);
    setTargetLatency(state.usbMode ? 25 : 40, false);
  } else {
    if (state.usbMode) {
      setSelectedCodec('pcm16', false);
      setSelectedChannels(2, false);
      setTargetLatency(25, false);
    } else {
      const mode = desiredWebRtcMode();
      setSelectedCodec(state.opusSupported ? 'opus' : 'adpcm', false);
      setSelectedChannels(2, false);
      setOpusFrameMs(10, false);
      setTargetLatency(mode === 'media' ? 0 : 40, false);
    }
  }
  syncSettingsControls();
  syncAudioSpecs();
  saveAudioPrefs();
  sendConfigUpdate();
  syncTransportMode();
}

function setTransportPref(pref, persist = true) {
  state.transportPref = pref === 'ws' ? 'ws' : 'webrtc';
  if (
    state.transportPref === 'ws' &&
    !state.webCodecsOpusSupported &&
    state.codec === 'opus'
  ) {
    state.codec = 'adpcm';
    sendConfigUpdate();
  }
  syncSettingsControls();
  syncAudioSpecs();
  if (persist) {
    saveAudioPrefs();
  }
  syncTransportMode();
}

function setWebRtcRed(enabled, persist = true) {
  state.webrtcRed = Boolean(enabled);
  syncSettingsControls();
  syncAudioSpecs();
  if (persist) {
    saveAudioPrefs();
  }
  if (state.playing && state.activeTransport === 'webrtc') {
    startWebRtc();
  }
}

function setSelectedChannels(ch, notifyServer) {
  state.channels = ch;
  syncSettingsControls();
  syncAudioSpecs();
  if (notifyServer) {
    state.profile = 'custom';
    syncSettingsControls();
    saveAudioPrefs();
    sendConfigUpdate();
    if (state.playing && state.activeTransport === 'webrtc') {
      startWebRtc();
    }
  }
}

function setOpusBitrate(bps, notifyServer) {
  state.opusBitrate = bps;
  syncSettingsControls();
  syncAudioSpecs();
  if (notifyServer) {
    saveAudioPrefs();
    sendConfigUpdate();
  }
}

function setOpusFrameMs(ms, notifyServer) {
  state.opusFrameMs = ms;
  syncSettingsControls();
  syncAudioSpecs();
  if (notifyServer) {
    saveAudioPrefs();
    sendConfigUpdate();
    if (state.playing && state.activeTransport === 'webrtc') {
      startWebRtc();
    }
  }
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
  state.webCodecsOpusSupported = supported;
  const rtcOpus = Boolean(
    !state.usbMode && state.serverWebRtc && window.RTCPeerConnection && window.isSecureContext
  );
  state.opusSupported = supported || rtcOpus;
  if (opusBtn) {
    opusBtn.disabled = !state.opusSupported;
    if (state.opusSupported) {
      opusBtn.title = rtcOpus
        ? 'Opus low-latency (64–256 kbps · UDP/WS)'
        : 'Opus low-latency (64–256 kbps)';
      if (!state.userSelectedCodec && state.profile !== 'studio' && !state.usbMode) {
        setSelectedCodec('opus', false);
        if (state.profile === 'balanced' && desiredWebRtcMode() === 'media') {
          state.targetLatencyMs = 0;
          state.effectiveTargetMs = 0;
        }
      } else if (
        state.transportPref === 'ws' &&
        !state.webCodecsOpusSupported &&
        state.codec === 'opus'
      ) {
        setSelectedCodec(state.usbMode ? 'pcm16' : 'adpcm', false);
      }
    } else {
      opusBtn.title = 'Opus requires HTTPS + WebRTC or WebCodecs AudioDecoder';
      if (state.codec === 'opus' || (!state.userSelectedCodec && state.profile !== 'studio')) {
        setSelectedCodec(state.usbMode ? 'pcm16' : 'adpcm', false);
      }
    }
  }
  syncSettingsControls();
  syncAudioSpecs();
}

function setSelectedCodec(codec, notifyServer) {
  state.codec = codec;
  syncSettingsControls();
  syncAudioSpecs();
  if (notifyServer) {
    state.userSelectedCodec = true;
    state.profile = 'custom';
    syncSettingsControls();
    saveAudioPrefs();
    sendConfigUpdate();
    syncTransportMode();
  }
}

function updateEngineBadge() {
  const canWorklet = Boolean(window.isSecureContext && window.AudioWorkletNode);
  if (state.usbMode || canWorklet) {
    el.httpHint.classList.add('hidden');
    return;
  }
  el.httpHint.textContent = '';
  if (state.lanMode) {
    const safeHttps =
      typeof state.localHttpsUrl === 'string' && state.localHttpsUrl.startsWith('https://')
        ? state.localHttpsUrl
        : null;
    if (!safeHttps) {
      el.httpHint.classList.add('hidden');
      return;
    }
    el.httpHint.append('Plain HTTP mode (WSTCP) — ');
    const certLink = document.createElement('a');
    certLink.href = '/https-setup';
    certLink.textContent = 'Install Local HTTPS Cert';
    const openLink = document.createElement('a');
    openLink.href = safeHttps;
    openLink.textContent = 'Open HTTPS';
    el.httpHint.append(certLink, ' then ', openLink, ' for Opus & PulsyxUDP.');
    el.httpHint.classList.remove('hidden');
    return;
  }
  el.httpHint.textContent =
    'Plain HTTP mode — enable Tailscale HTTPS on your PC for AudioWorklet and Opus.';
  el.httpHint.classList.remove('hidden');
}

function totalDrops() {
  if (state.activeTransport === 'webrtc') {
    return state.underruns;
  }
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
  if (state.activeTransport === 'webrtc' && el.bgAudio && el.bgAudio.paused) {
    el.bgAudio.play().catch(() => {});
  } else if (state.usingMediaBridge && el.bgAudio && el.bgAudio.paused) {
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

function applyWebRtcJitterTarget() {
  if (!state.pc || typeof state.pc.getReceivers !== 'function') return;
  const raw = Number(state.targetLatencyMs);
  const targetMs = Math.max(0, Math.min(400, Number.isFinite(raw) ? raw : 0));
  for (const receiver of state.pc.getReceivers()) {
    if (receiver.track && receiver.track.kind !== 'audio') continue;
    try {
      if ('jitterBufferTarget' in receiver) {
        receiver.jitterBufferTarget = targetMs;
      }
    } catch {
      // Ignore unsupported jitterBufferTarget
    }
    try {
      if ('playoutDelayHint' in receiver) {
        receiver.playoutDelayHint = targetMs / 1000;
      }
    } catch {
      // Ignore unsupported playoutDelayHint
    }
  }
}

function pushBufferConfigToPlayers() {
  const cfg = {
    type: 'config',
    adaptive: true,
    minTargetMs: state.targetLatencyMs,
    maxTargetMs: 400,
    targetLatencyMs: state.targetLatencyMs,
  };
  if (state.workletNode) {
    state.workletNode.port.postMessage(cfg);
  }
  if (state.fallbackPlayer) {
    state.fallbackPlayer.setConfig(cfg);
  }
  applyWebRtcJitterTarget();
}

function sendHostEvent(message, level = 'info') {
  if (state.ws && state.ws.readyState === WebSocket.OPEN) {
    try {
      state.ws.send(JSON.stringify({ type: 'event', message, level }));
    } catch {
      // Ignore send errors
    }
  }
}

function detachWebRtcVisualizer() {
  if (state.webrtcSource) {
    try {
      state.webrtcSource.disconnect();
    } catch {
      // Ignore disconnect error
    }
    state.webrtcSource = null;
  }
  state.webrtcAnalyser = null;
}

function attachWebRtcVisualizer() {
  if (!state.audioCtx || !state.webrtcStream || document.hidden) return;
  detachWebRtcVisualizer();
  try {
    const src = state.audioCtx.createMediaStreamSource(state.webrtcStream);
    const analyser = state.audioCtx.createAnalyser();
    analyser.fftSize = 256;
    src.connect(analyser);
    state.webrtcSource = src;
    state.webrtcAnalyser = analyser;
  } catch {
    // Visualizer tap optional
  }
}

async function ensureAudioContext() {
  setPlaybackAudioSession();
  if (!state.audioCtx) {
    const Ctx = window.AudioContext || window.webkitAudioContext;
    state.audioCtx = new Ctx({
      sampleRate: state.sampleRate,
      latencyHint: 'interactive',
    });
    state.audioCtx.addEventListener('statechange', () => {
      if (
        state.playing &&
        !(state.activeTransport === 'webrtc' && document.hidden) &&
        (state.audioCtx.state === 'suspended' || state.audioCtx.state === 'interrupted')
      ) {
        resumeBackgroundAudio();
      }
    });

    state.gainNode = state.audioCtx.createGain();
    state.gainNode.gain.value = state.muted ? 0 : Number(el.volumeSlider.value) / 100;
  }

  if (state.audioCtx.state === 'suspended' || state.audioCtx.state === 'interrupted') {
    await state.audioCtx.resume();
  }
}

async function ensureWsAudioPipeline() {
  await ensureAudioContext();
  if (state.wsPipelineReady) return;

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
    el.bgAudio.loop = false;
    el.bgAudio.removeAttribute('src');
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
    pushBufferConfigToPlayers();
    state.workletNode.port.onmessage = (ev) => {
      const d = ev.data;
      if (d && d.type === 'telemetry') {
        state.bufferMs = d.bufferMs;
        state.underruns = d.underruns || 0;
        state.overflows = d.overflows || 0;
        state.workletDrops = state.underruns + state.overflows;
        state.drops = totalDrops();
        if (typeof d.effectiveTargetMs === 'number') {
          state.effectiveTargetMs = d.effectiveTargetMs;
        }
        if (typeof d.jitterPeakMs === 'number') {
          state.jitterPeakMs = d.jitterPeakMs;
        }
        if (typeof d.maxArrivalGapMs === 'number') {
          state.maxArrivalGapThisSec = Math.max(state.maxArrivalGapThisSec, d.maxArrivalGapMs);
        }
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
    pushBufferConfigToPlayers();
    state.usingWorklet = false;
  }
  if (!state.opusDecoder) {
    state.opusDecoder = new OpusWebCodecsDecoder(
      (left, right, fromBeforeSilence) => {
        if (state.usingWorklet && state.workletNode) {
          state.workletNode.port.postMessage(
            { type: 'pcm_f32', left, right, fromBeforeSilence: !!fromBeforeSilence },
            [left.buffer, right.buffer]
          );
        } else if (state.fallbackPlayer && !fromBeforeSilence) {
          state.fallbackPlayer.ingestFloat32(left, right);
        }
      },
      (err) => {
        state.decoderDrops++;
        state.drops = totalDrops();
        const now = performance.now();
        if (now - state.lastDecoderErrLogAt >= 3000) {
          state.lastDecoderErrLogAt = now;
          sendHostEvent(
            `Opus decoder: ${err && err.message ? err.message : String(err)}`,
            'warn'
          );
        }
      }
    );
  }
  state.wsPipelineReady = true;
}

function syncMuteButton() {
  if (!el.muteBtn) return;
  el.muteBtn.classList.toggle('active', state.muted);
  el.muteBtn.setAttribute('aria-label', state.muted ? 'Unmute' : 'Mute');
  if (el.muteIcon) {
    el.muteIcon.innerHTML = state.muted
      ? '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/>'
      : '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>';
  }
}

function syncVolumeReadout() {
  if (el.volumeVal) {
    el.volumeVal.textContent = state.muted ? 'Muted' : `${state.volume}%`;
    el.volumeVal.classList.toggle('is-muted', state.muted);
  }
  updateSliderTrack(el.volumeSlider);
}

function applyRemoteVolume(volume, muted) {
  const clamped = Math.max(0, Math.min(100, Math.round(Number(volume))));
  state.volume = Number.isFinite(clamped) ? clamped : 100;
  state.muted = Boolean(muted);
  if (el.volumeSlider) {
    el.volumeSlider.value = String(state.volume);
  }
  syncMuteButton();
  syncVolumeReadout();
  applyActiveVolume();
}

function sendVolumeUpdate(immediate = false) {
  clearTimeout(state.volumeSendTimer);
  state.volumeSendTimer = null;
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) return;

  const transmit = () => {
    state.lastVolumeSentAt = performance.now();
    if (state.ws && state.ws.readyState === WebSocket.OPEN) {
      state.ws.send(
        JSON.stringify({
          type: 'volume',
          volume: state.volume,
          muted: state.muted,
        })
      );
    }
  };

  const elapsed = performance.now() - state.lastVolumeSentAt;
  if (immediate || elapsed >= 35) {
    transmit();
  } else {
    state.volumeSendTimer = setTimeout(transmit, 35 - elapsed);
  }
}

function applyActiveVolume() {
  if (state.activeTransport === 'webrtc' && el.bgAudio) {
    el.bgAudio.muted = state.muted;
    el.bgAudio.volume = 1.0;
    if (state.gainNode) state.gainNode.gain.value = 0;
  } else {
    if (state.gainNode) state.gainNode.gain.value = state.muted ? 0 : 1.0;
    if (el.bgAudio && state.usingMediaBridge) {
      el.bgAudio.muted = false;
      el.bgAudio.volume = 1.0;
    }
  }
}

function resetWsPlayers() {
  if (state.workletNode) {
    state.workletNode.port.postMessage({ type: 'reset' });
    pushBufferConfigToPlayers();
  }
  if (state.fallbackPlayer) {
    state.fallbackPlayer.reset();
    pushBufferConfigToPlayers();
  }
  if (state.opusDecoder) {
    state.opusDecoder.reset();
  }
}

function stopWebRtc(notifyServer) {
  clearTimeout(state.webrtcFallbackTimer);
  state.webrtcFallbackTimer = null;

  detachWebRtcVisualizer();

  if (state.dc) {
    const oldDc = state.dc;
    state.dc = null;
    try {
      oldDc.onopen = null;
      oldDc.onmessage = null;
      oldDc.onclose = null;
      oldDc.onerror = null;
      oldDc.close();
    } catch {
      // Ignore close error
    }
  }

  if (state.pc) {
    const oldPc = state.pc;
    state.pc = null;
    try {
      oldPc.onconnectionstatechange = null;
      oldPc.ontrack = null;
      oldPc.close();
    } catch {
      // Ignore close error
    }
  }
  state.webrtcMode = null;
  state.webrtcStream = null;
  state.webrtcPrevStats = null;
  state.webrtcKbps = 0;
  state.neteqTargetMs = 0;
  state.neteqMinMs = 0;

  const wasWebRtc =
    state.activeTransport === 'webrtc' || state.activeTransport === 'webrtc-dc';
  state.activeTransport = 'ws';

  if (el.bgAudio) {
    el.bgAudio.loop = false;
    el.bgAudio.removeAttribute('src');
    el.bgAudio.srcObject =
      state.usingMediaBridge && state.mediaStreamDest ? state.mediaStreamDest.stream : null;
    applyActiveVolume();
    if (state.playing && state.usingMediaBridge) {
      el.bgAudio.play().catch(() => {});
    }
  }

  if (notifyServer && state.ws && state.ws.readyState === WebSocket.OPEN) {
    try {
      state.ws.send(JSON.stringify({ type: 'webrtc_stop' }));
    } catch {
      // Ignore send error
    }
  }

  if (wasWebRtc) {
    syncSettingsControls();
    syncAudioSpecs();
  }
}

async function fallbackToWebSocket(reason) {
  sendHostEvent(`${reason}; using WebSocket`, 'warn');
  if (state.playing) {
    await ensureWsAudioPipeline();
    await activateBackgroundOutput();
  }
  stopWebRtc(true);
  resetWsPlayers();
  if (!state.webCodecsOpusSupported && state.codec === 'opus') {
    setSelectedCodec('adpcm', false);
    sendConfigUpdate();
  }
  if (state.playing) {
    el.statusDot.className = 'pulse-dot live';
    el.statusText.textContent = 'Live';
  }
  syncSettingsControls();
  syncAudioSpecs();
}

async function startWebRtc() {
  stopWebRtc(false);
  const mode = desiredWebRtcMode();
  if (!state.playing || !state.ws || state.ws.readyState !== WebSocket.OPEN || !mode) {
    return;
  }

  const pc = new RTCPeerConnection({ iceServers: [] });
  state.pc = pc;
  state.webrtcMode = mode;

  if (mode === 'datachannel') {
    const dc = pc.createDataChannel('pulsyx-audio', {
      ordered: false,
      maxRetransmits: 0,
    });
    dc.binaryType = 'arraybuffer';
    state.dc = dc;

    dc.onopen = () => {
      if (pc !== state.pc || state.dc !== dc) return;
      clearTimeout(state.webrtcFallbackTimer);
      state.webrtcFallbackTimer = null;
      state.activeTransport = 'webrtc-dc';
      state.lastSeq = null;
      state.webrtcPrevStats = null;
      state.webrtcKbps = 0;
      resetWsPlayers();
      if (el.bgAudio && state.usingMediaBridge && state.mediaStreamDest) {
        el.bgAudio.srcObject = state.mediaStreamDest.stream;
        el.bgAudio.play().catch(() => {});
      }
      applyActiveVolume();
      el.statusDot.className = 'pulse-dot live';
      el.statusText.textContent = 'Live';
      syncSettingsControls();
      syncAudioSpecs();
    };

    dc.onmessage = (ev) => {
      if (pc !== state.pc || state.dc !== dc || !state.playing) return;
      if (ev.data instanceof ArrayBuffer) {
        state.lastPacketAt = performance.now();
        state.bytesThisSecond += ev.data.byteLength;
        ingestBinaryFrame(ev.data);
      }
    };

    dc.onclose = () => {
      if (state.playing && pc === state.pc && state.dc === dc) {
        fallbackToWebSocket('UDP Fast channel closed');
      }
    };
  } else {
    pc.addTransceiver('audio', { direction: 'recvonly' });

    pc.ontrack = (ev) => {
      if (pc !== state.pc) return;
      const remoteStream = ev.streams && ev.streams[0] ? ev.streams[0] : new MediaStream([ev.track]);
      state.webrtcStream = remoteStream;
      if (el.bgAudio) {
        el.bgAudio.loop = false;
        el.bgAudio.removeAttribute('src');
        el.bgAudio.srcObject = remoteStream;
        el.bgAudio.muted = state.muted;
        el.bgAudio.volume = state.muted ? 0 : Number(el.volumeSlider.value) / 100;
        el.bgAudio.play().catch(() => {});
      }
      applyWebRtcJitterTarget();
      if (!document.hidden) {
        attachWebRtcVisualizer();
      } else {
        detachWebRtcVisualizer();
        if (state.audioCtx && state.audioCtx.state === 'running') {
          state.audioCtx.suspend().catch(() => {});
        }
      }
    };
  }

  pc.onconnectionstatechange = () => {
    if (pc !== state.pc) return;
    const cs = pc.connectionState;
    if (cs === 'connected') {
      if (mode === 'media') {
        clearTimeout(state.webrtcFallbackTimer);
        state.webrtcFallbackTimer = null;
        state.activeTransport = 'webrtc';
        state.webrtcPrevStats = null;
        state.webrtcKbps = 0;
        state.neteqTargetMs = 0;
        state.neteqMinMs = 0;
        resetWsPlayers();
        applyActiveVolume();
        applyWebRtcJitterTarget();
        el.statusDot.className = 'pulse-dot live';
        el.statusText.textContent = 'Live';
        syncSettingsControls();
        syncAudioSpecs();
      }
    } else if ((cs === 'failed' || cs === 'closed') && state.playing) {
      fallbackToWebSocket(`WebRTC ICE ${cs}`);
    }
  };

  state.webrtcFallbackTimer = setTimeout(() => {
    const activeOk =
      mode === 'datachannel'
        ? state.activeTransport === 'webrtc-dc'
        : state.activeTransport === 'webrtc';
    if (state.playing && state.pc === pc && !activeOk) {
      fallbackToWebSocket('WebRTC UDP timed out');
    }
  }, 3000);

  try {
    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    if (pc !== state.pc) return;

    if (pc.iceGatheringState !== 'complete') {
      await new Promise((resolve) => {
        const timer = setTimeout(resolve, 400);
        const onState = () => {
          if (pc.iceGatheringState === 'complete') {
            clearTimeout(timer);
            pc.removeEventListener('icegatheringstatechange', onState);
            resolve();
          }
        };
        pc.addEventListener('icegatheringstatechange', onState);
      });
    }

    if (pc !== state.pc || !state.playing || !state.ws || state.ws.readyState !== WebSocket.OPEN) {
      return;
    }

    state.ws.send(
      JSON.stringify({
        type: 'webrtc_offer',
        mode,
        codec: state.codec,
        sdp: pc.localDescription.sdp,
        channels: state.channels,
        opusFrameMs: state.opusFrameMs,
        bitrate: state.opusBitrate,
        red: state.webrtcRed,
      })
    );
  } catch (err) {
    if (pc === state.pc && state.playing) {
      fallbackToWebSocket(`WebRTC setup failed: ${err && err.message ? err.message : err}`);
    }
  }
}

async function syncTransportMode() {
  if (!state.playing || !state.ws || state.ws.readyState !== WebSocket.OPEN) return;
  const wantMode = desiredWebRtcMode();
  if (wantMode) {
    if (!state.pc || state.webrtcMode !== wantMode) {
      startWebRtc();
    }
  } else if (state.pc || state.activeTransport === 'webrtc' || state.activeTransport === 'webrtc-dc') {
    await ensureWsAudioPipeline();
    await activateBackgroundOutput();
    stopWebRtc(true);
    resetWsPlayers();
    if (!state.webCodecsOpusSupported && state.codec === 'opus') {
      setSelectedCodec('adpcm', false);
      sendConfigUpdate();
    }
  } else if (!state.wsPipelineReady) {
    await ensureWsAudioPipeline();
    await activateBackgroundOutput();
    resetWsPlayers();
  }
}

async function pollWebRtcStats() {
  if ((state.activeTransport !== 'webrtc' && state.activeTransport !== 'webrtc-dc') || !state.pc) {
    return;
  }
  try {
    const report = await state.pc.getStats();
    let inbound = null;
    let activePair = null;
    report.forEach((stat) => {
      if (stat.type === 'inbound-rtp' && (stat.kind === 'audio' || stat.mediaType === 'audio')) {
        inbound = stat;
      } else if (
        stat.type === 'candidate-pair' &&
        (stat.nominated || stat.state === 'succeeded') &&
        stat.bytesSent !== undefined
      ) {
        if (!activePair || stat.nominated) activePair = stat;
      }
    });

    if (activePair && typeof activePair.currentRoundTripTime === 'number') {
      state.rttMs = Math.round(activePair.currentRoundTripTime * 1000);
    }

    if (state.activeTransport === 'webrtc' && inbound) {
      const nowMs = performance.now();
      const bytes = Number(inbound.bytesReceived || 0);
      const jbDelay = Number(inbound.jitterBufferDelay || 0);
      const jbCount = Number(inbound.jitterBufferEmittedCount || 0);
      const hasTarget = typeof inbound.jitterBufferTargetDelay === 'number';
      const hasMin = typeof inbound.jitterBufferMinimumDelay === 'number';
      const jbTarget = hasTarget ? Number(inbound.jitterBufferTargetDelay) : 0;
      const jbMin = hasMin ? Number(inbound.jitterBufferMinimumDelay) : 0;
      const prev = state.webrtcPrevStats;

      if (prev && nowMs > prev.ts) {
        const dtSec = (nowMs - prev.ts) / 1000;
        const dBytes = Math.max(0, bytes - prev.bytes);
        state.webrtcKbps = Math.round((dBytes * 8) / (dtSec * 1000));
        const dJbDelay = jbDelay - prev.jbDelay;
        const dJbCount = jbCount - prev.jbCount;
        if (dJbCount > 0 && dJbDelay >= 0) {
          state.bufferMs = Math.round((dJbDelay / dJbCount) * 1000);
        } else if (jbCount > 0) {
          state.bufferMs = Math.round((jbDelay / jbCount) * 1000);
        }
        if (hasTarget) {
          const dTarget = jbTarget - (prev.hasTarget ? prev.jbTarget : 0);
          if (dJbCount > 0 && dTarget >= 0) {
            state.neteqTargetMs = Math.round((dTarget / dJbCount) * 1000);
          } else if (jbCount > 0) {
            state.neteqTargetMs = Math.round((jbTarget / jbCount) * 1000);
          }
        }
        if (hasMin) {
          const dMin = jbMin - (prev.hasMin ? prev.jbMin : 0);
          if (dJbCount > 0 && dMin >= 0) {
            state.neteqMinMs = Math.round((dMin / dJbCount) * 1000);
          } else if (jbCount > 0) {
            state.neteqMinMs = Math.round((jbMin / jbCount) * 1000);
          }
        }
      } else if (jbCount > 0) {
        state.bufferMs = Math.round((jbDelay / jbCount) * 1000);
        if (hasTarget) state.neteqTargetMs = Math.round((jbTarget / jbCount) * 1000);
        if (hasMin) state.neteqMinMs = Math.round((jbMin / jbCount) * 1000);
      }

      state.webrtcPrevStats = {
        ts: nowMs,
        bytes,
        jbDelay,
        jbCount,
        jbTarget,
        jbMin,
        hasTarget,
        hasMin,
      };
      state.jitterPeakMs = Math.round(Number(inbound.jitter || 0) * 1000);
      state.seqDrops = Math.max(0, Number(inbound.packetsLost || 0));
      state.underruns = Math.max(0, Number(inbound.concealmentEvents || 0));
      state.overflows = 0;
      state.workletDrops = state.underruns;
      state.decoderDrops = 0;
      state.drops = totalDrops();
    }
  } catch {
    // Ignore transient getStats error
  }
}

function ingestSinglePacket(buf) {
  if (buf.byteLength < HEADER_LEN) return;
  const view = new DataView(buf);
  const seq = view.getUint32(4, true);
  if (state.lastSeq !== null) {
    const diff = (seq - state.lastSeq) >>> 0;
    if (diff === 0 || diff >= 0x80000000) {
      return;
    }
    if (diff > 1) {
      state.seqDrops += diff - 1;
      state.drops = totalDrops();
    }
  }
  state.lastSeq = seq;

  const u8 = new Uint8Array(buf);
  const payloadType = u8[2];
  const channels = u8[3];

  if (payloadType === PAYLOAD_SILENCE) {
    state.isSilent = true;
    if (state.opusDecoder) state.opusDecoder.markSilence();
    if (!state.usingWorklet && state.fallbackPlayer) state.fallbackPlayer.markSilence();
  } else {
    state.isSilent = false;
  }

  if (payloadType === PAYLOAD_OPUS && state.opusDecoder && buf.byteLength > HEADER_LEN + 2) {
    const frameCount = view.getUint16(HEADER_LEN, true);
    const opusBytes = u8.subarray(HEADER_LEN + 2);
    if (state.opusDecoder.configure(channels)) {
      state.opusDecoder.decode(opusBytes, frameCount);
    }
    return;
  }

  if (state.usingWorklet && state.workletNode) {
    state.workletNode.port.postMessage(buf, [buf]);
  } else if (state.fallbackPlayer) {
    state.fallbackPlayer.ingestPacket(buf);
  }
}

function ingestBinaryFrame(buf) {
  if (buf.byteLength >= 4) {
    const u8 = new Uint8Array(buf);
    if (u8[0] === PACKET_MAGIC && u8[1] === 2) {
      const view = new DataView(buf);
      let off = 2;
      while (off + 2 <= buf.byteLength) {
        const len = view.getUint16(off, true);
        off += 2;
        if (len === 0 || off + len > buf.byteLength) break;
        const subBuf = buf.slice(off, off + len);
        ingestSinglePacket(subBuf);
        off += len;
      }
      return;
    }
  }
  ingestSinglePacket(buf);
}

function buildWsUrl() {
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const params = new URLSearchParams({
    codec: state.codec,
    channels: String(state.channels),
    opusFrameMs: String(state.opusFrameMs),
    bitrate: String(state.opusBitrate),
  });
  if (canUseWebRtc()) {
    params.set('audio', '0');
  }
  return `${proto}//${location.host}/ws?${params.toString()}`;
}

function connectWebSocket() {
  if (!state.playing) return;
  clearTimeout(state.reconnectTimer);
  if (state.ws && (state.ws.readyState === WebSocket.OPEN || state.ws.readyState === WebSocket.CONNECTING)) {
    try {
      state.ws.onclose = null;
      state.ws.close();
    } catch {
      // Ignore close error
    }
  }

  const ws = new WebSocket(buildWsUrl());
  ws.binaryType = 'arraybuffer';
  state.ws = ws;
  state.lastPacketAt = performance.now();
  state.probePending = false;
  state.handoffDeadline = 0;
  el.statusText.textContent = 'Connecting stream...';

  ws.onopen = () => {
    const now = performance.now();
    state.lastSeq = null;
    state.lastPacketAt = now;
    state.connectedAt = now;
    state.probePending = false;
    state.handoffDeadline = 0;
    el.statusDot.className = 'pulse-dot live';
    el.statusText.textContent = canUseWebRtc() ? 'Connecting...' : 'Live audio streaming';

    if (state.audioCtx && state.audioCtx.state !== 'running') {
      resumeBackgroundAudio();
    }

    clearInterval(state.pingTimer);
    state.pingTimer = setInterval(() => {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'ping', t: performance.now() }));
      }
    }, 2000);
    ws.send(JSON.stringify({ type: 'ping', t: performance.now() }));

    if (canUseWebRtc()) {
      startWebRtc();
    }
  };

  ws.onmessage = (event) => {
    state.lastPacketAt = performance.now();
    state.probePending = false;
    state.handoffDeadline = 0;

    if (event.data instanceof ArrayBuffer) {
      const buf = event.data;
      state.bytesThisSecond += buf.byteLength;
      ingestBinaryFrame(buf);
      return;
    }

    try {
      const msg = JSON.parse(event.data);
      if (msg.type === 'hello') {
        if (msg.deviceName) el.deviceLabel.textContent = msg.deviceName;
        if (typeof msg.usbMode === 'boolean') {
          state.usbMode = msg.usbMode || IS_USB_HOST;
          if (state.usbMode) {
            const prevCodec = state.codec;
            applyUsbImplicitProfile();
            if (prevCodec !== state.codec) {
              sendConfigUpdate();
            }
          }
        }
        if (typeof msg.lanMode === 'boolean') {
          state.lanMode = msg.lanMode && !state.usbMode;
        }
        if (typeof msg.localHttpsUrl === 'string') {
          state.localHttpsUrl = msg.localHttpsUrl;
        } else if (msg.localHttpsUrl === null) {
          state.localHttpsUrl = null;
        }
        if (typeof msg.hasLocalCert === 'boolean') {
          state.hasLocalCert = msg.hasLocalCert;
        }
        if (typeof msg.webrtc === 'boolean') {
          state.serverWebRtc =
            msg.webrtc && !state.usbMode && (!state.lanMode || window.isSecureContext);
        }
        updateEngineBadge();
        if (typeof msg.volume === 'number') {
          applyRemoteVolume(msg.volume, Boolean(msg.muted));
        }
        syncSettingsControls();
        syncAudioSpecs();
      } else if (msg.type === 'volume') {
        if (typeof msg.volume === 'number') {
          applyRemoteVolume(msg.volume, Boolean(msg.muted));
        }
      } else if (msg.type === 'pong') {
        state.rttMs = Math.max(0, performance.now() - msg.t);
        if (msg.deviceName) el.deviceLabel.textContent = msg.deviceName;
      } else if (msg.type === 'webrtc_answer') {
        if (state.pc && msg.sdp) {
          const pcRef = state.pc;
          pcRef
            .setRemoteDescription({ type: 'answer', sdp: msg.sdp })
            .then(() => {
              if (pcRef === state.pc) applyWebRtcJitterTarget();
            })
            .catch((err) => {
              fallbackToWebSocket(
                `WebRTC answer rejected: ${err && err.message ? err.message : err}`
              );
            });
        }
      } else if (msg.type === 'webrtc_error') {
        fallbackToWebSocket(msg.message || 'WebRTC server error');
      }
    } catch {
      // Ignore malformed control text
    }
  };

  ws.onclose = () => {
    clearInterval(state.pingTimer);
    stopWebRtc(false);
    if (!state.playing) return;
    if (navigator.onLine === false) {
      el.statusDot.className = 'pulse-dot error';
      el.statusText.textContent = 'Offline — waiting for network';
      return;
    }
    el.statusDot.className = 'pulse-dot error';
    const delay = Math.min(4000, 250 * Math.pow(1.6, state.reconnectAttempts++));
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
  state.underruns = 0;
  state.overflows = 0;
  state.workletDrops = 0;
  state.decoderDrops = 0;
  state.reconnects = 0;
  state.reconnectAttempts = 0;
  state.maxArrivalGapThisSec = 0;
  state.drops = 0;
  el.playBtn.classList.add('active');
  el.playIcon.innerHTML =
    '<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor"><rect x="6" y="6" width="12" height="12" rx="2"/></svg>';
  el.playText.textContent = 'Stop Listening';

  try {
    if (state.opusDetectPromise) {
      await state.opusDetectPromise;
    }
    await ensureAudioContext();
    if (canUseWebRtc()) {
      if (el.bgAudio) {
        el.bgAudio.srcObject = null;
        el.bgAudio.src = createSilentWavUrl();
        el.bgAudio.loop = true;
        el.bgAudio.muted = false;
        el.bgAudio.volume = 0.01;
        await el.bgAudio.play().catch(() => {});
      }
    } else {
      await ensureWsAudioPipeline();
      await activateBackgroundOutput();
      resetWsPlayers();
    }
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
  clearTimeout(state.volumeSendTimer);
  state.volumeSendTimer = null;
  clearInterval(state.pingTimer);
  stopWebRtc(true);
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
        opusFrameMs: state.opusFrameMs,
        bitrate: state.opusBitrate,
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

function setTargetLatency(ms, persist = true) {
  const minMs =
    state.activeTransport === 'webrtc' || desiredWebRtcMode() === 'media'
      ? 0
      : state.usbMode
        ? 10
        : 20;
  const raw = Number(ms);
  const fallback = minMs === 0 ? 0 : state.usbMode ? 25 : 40;
  state.targetLatencyMs = Math.max(minMs, Math.min(400, Number.isFinite(raw) ? raw : fallback));
  state.effectiveTargetMs = Math.max(state.targetLatencyMs, state.effectiveTargetMs);
  syncSettingsControls();
  syncAudioSpecs();
  pushBufferConfigToPlayers();
  if (persist) {
    state.profile = 'custom';
    syncSettingsControls();
    saveAudioPrefs();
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
  if (state.activeTransport === 'webrtc' && state.webrtcAnalyser && state.playing) {
    const td = state.webrtcWaveData;
    state.webrtcAnalyser.getFloatTimeDomainData(td);
    let sum = 0;
    for (let i = 0; i < td.length; i++) {
      sum += td[i] * td[i];
    }
    const rms = Math.sqrt(sum / td.length);
    const step = Math.max(1, Math.floor(td.length / 64));
    for (let i = 0; i < 64; i++) {
      state.waveform[i] = td[Math.min(td.length - 1, i * step)];
    }
    state.rmsL = rms;
    state.rmsR = rms;
    state.isSilent = rms < 0.0008;
  } else if (!state.usingWorklet && state.fallbackPlayer && state.playing) {
    const t = state.fallbackPlayer.getTelemetry();
    state.bufferMs = t.bufferMs;
    state.underruns = t.underruns || 0;
    state.overflows = t.overflows || 0;
    state.workletDrops = t.drops || 0;
    state.drops = totalDrops();
    if (typeof t.effectiveTargetMs === 'number') state.effectiveTargetMs = t.effectiveTargetMs;
    if (typeof t.jitterPeakMs === 'number') state.jitterPeakMs = t.jitterPeakMs;
    if (typeof t.maxArrivalGapMs === 'number') {
      state.maxArrivalGapThisSec = Math.max(state.maxArrivalGapThisSec, t.maxArrivalGapMs);
    }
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

document.querySelectorAll('#transportSeg .seg-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    if (btn.disabled) return;
    setTransportPref(btn.dataset.transport, true);
  });
});

document.querySelectorAll('#codecSeg .seg-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    if (btn.disabled) return;
    setSelectedCodec(btn.dataset.codec, true);
  });
});

document.querySelectorAll('#bitrateSeg .seg-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    if (btn.disabled) return;
    setOpusBitrate(Number(btn.dataset.bitrate), true);
  });
});

document.querySelectorAll('#opusFrameSeg .seg-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    if (btn.disabled) return;
    setOpusFrameMs(Number(btn.dataset.opusFrame), true);
  });
});

document.querySelectorAll('#redSeg .seg-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    if (btn.disabled) return;
    setWebRtcRed(btn.dataset.red === 'true', true);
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
  const val = Math.max(0, Math.min(100, Math.round(Number(e.target.value))));
  state.volume = Number.isFinite(val) ? val : 100;
  if (state.muted && state.volume > 0) {
    state.muted = false;
    syncMuteButton();
  }
  syncVolumeReadout();
  applyActiveVolume();
  sendVolumeUpdate(false);
});

el.volumeSlider.addEventListener('change', () => {
  sendVolumeUpdate(true);
});

el.muteBtn.addEventListener('click', () => {
  state.muted = !state.muted;
  syncMuteButton();
  syncVolumeReadout();
  applyActiveVolume();
  sendVolumeUpdate(true);
});

setInterval(async () => {
  const wsKbps = Math.round((state.bytesThisSecond * 8) / 1000);
  state.bytesThisSecond = 0;

  if (state.playing) {
    if ((state.activeTransport === 'webrtc' || state.activeTransport === 'webrtc-dc') && state.pc) {
      await pollWebRtcStats();
    }
    if (
      state.activeTransport !== 'webrtc' &&
      !state.usingWorklet &&
      state.fallbackPlayer &&
      document.hidden
    ) {
      const t = state.fallbackPlayer.getTelemetry();
      state.bufferMs = t.bufferMs;
      state.underruns = t.underruns || 0;
      state.overflows = t.overflows || 0;
      state.workletDrops = t.drops || 0;
      if (typeof t.effectiveTargetMs === 'number') state.effectiveTargetMs = t.effectiveTargetMs;
      if (typeof t.jitterPeakMs === 'number') state.jitterPeakMs = t.jitterPeakMs;
      if (typeof t.maxArrivalGapMs === 'number') {
        state.maxArrivalGapThisSec = Math.max(state.maxArrivalGapThisSec, t.maxArrivalGapMs);
      }
    }
    const kbps = state.activeTransport === 'webrtc' ? state.webrtcKbps : wsKbps;
    state.drops = totalDrops();
    syncAudioSpecs();

    const now = performance.now();
    if (state.ws && state.ws.readyState === WebSocket.OPEN) {
      if (state.connectedAt > 0 && now - state.connectedAt >= 5000) {
        state.reconnectAttempts = 0;
      }
      const silentFor = now - state.lastPacketAt;
      const handoffExpired = state.handoffDeadline > 0 && now >= state.handoffDeadline;
      if (silentFor > 6000 || handoffExpired) {
        state.reconnects++;
        sendHostEvent('Watchdog recycling stalled socket', 'warn');
        state.reconnectAttempts = 0;
        try {
          state.ws.close();
        } catch {
          // Ignore close error
        }
        return;
      }
      if (silentFor > 3000 && !state.probePending) {
        state.probePending = true;
        try {
          state.ws.send(JSON.stringify({ type: 'ping', t: now }));
        } catch {
          // Ignore send error
        }
      }

      const activeFrame = state.codec === 'opus' ? state.opusFrameMs : state.frameMs;
      const totalMs = Math.round(state.rttMs / 2 + state.bufferMs + activeFrame);
      state.ws.send(
        JSON.stringify({
          type: 'stats',
          latencyMs: totalMs,
          rttMs: Math.round(state.rttMs),
          bufferMs: Math.round(state.bufferMs),
          bitrateKbps: kbps,
          drops: state.drops,
          effectiveTargetMs:
            state.activeTransport === 'webrtc'
              ? Math.round(state.neteqTargetMs || state.bufferMs)
              : Math.round(state.effectiveTargetMs),
          neteqMinMs: state.activeTransport === 'webrtc' ? Math.round(state.neteqMinMs) : 0,
          jitterPeakMs: Math.round(state.jitterPeakMs),
          maxArrivalGapMs: Math.round(state.maxArrivalGapThisSec),
          underruns: state.underruns,
          overflows: state.overflows,
          seqDrops: state.seqDrops,
          decoderDrops: state.decoderDrops,
          reconnects: state.reconnects,
          opusFrameMs: activeFrame,
          opusBitrateKbps: state.codec === 'opus' ? Math.round(state.opusBitrate / 1000) : kbps,
          adaptive: true,
          netType: getNetType(),
          transport: state.activeTransport,
        })
      );
      state.maxArrivalGapThisSec = 0;
    }
    if (state.ws && state.ws.readyState === WebSocket.OPEN) {
      if (state.isSilent) {
        el.statusDot.className = 'pulse-dot silent';
        el.statusText.textContent = 'Silent';
      } else {
        el.statusDot.className = 'pulse-dot live';
        el.statusText.textContent = 'Live';
      }
    }
  }
}, 1000);

window.addEventListener('online', () => {
  if (!state.playing) return;
  state.reconnectAttempts = 0;
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) {
    connectWebSocket();
  }
});

window.addEventListener('offline', () => {
  if (!state.playing) return;
  el.statusDot.className = 'pulse-dot error';
  el.statusText.textContent = 'Offline — waiting for network';
});

const netConn = navigator.connection || navigator.mozConnection || navigator.webkitConnection;
if (netConn && typeof netConn.addEventListener === 'function') {
  netConn.addEventListener('change', () => {
    if (!state.playing) return;
    const net = getNetType();
    const isCell = net.includes('cellular');
    if (state.workletNode) {
      state.workletNode.port.postMessage({
        type: 'network_hint',
        floorBumpMs: isCell ? 80 : 60,
      });
    }
    sendHostEvent(`Network changed (${net})`, 'info');
    if (state.ws && state.ws.readyState === WebSocket.OPEN) {
      state.probePending = true;
      state.handoffDeadline = performance.now() + 2500;
      try {
        state.ws.send(JSON.stringify({ type: 'ping', t: performance.now() }));
      } catch {
        // Ignore send error
      }
    } else {
      state.reconnectAttempts = 0;
      connectWebSocket();
    }
  });
}

document.addEventListener('visibilitychange', async () => {
  if (!state.playing) return;
  if (document.hidden) {
    stopVisualLoop();
    if (state.activeTransport === 'webrtc') {
      detachWebRtcVisualizer();
      if (state.audioCtx && state.audioCtx.state === 'running') {
        state.audioCtx.suspend().catch(() => {});
      }
    }
    return;
  }
  await resumeBackgroundAudio();
  if (state.activeTransport === 'webrtc') {
    attachWebRtcVisualizer();
  }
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

loadAudioPrefs();
initTheme();
updateEngineBadge();
syncSettingsControls();
syncAudioSpecs();
updateSliderTrack(el.latencySlider);
updateSliderTrack(el.volumeSlider);
state.opusDetectPromise = detectOpusSupport();
fetchHostInfo();
measureCanvas();
drawVisualsFrame();
