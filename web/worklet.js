// Pulsyx AudioWorkletProcessor: low-jitter adaptive ring-buffer player + PCM16/IMA-ADPCM decoder

const PACKET_MAGIC = 0x50;
const PACKET_VERSION = 1;
const HEADER_LEN = 12;

const PAYLOAD_PCM16 = 0;
const PAYLOAD_ADPCM = 1;
const PAYLOAD_SILENCE = 2;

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
  if (nibble & 8) {
    state.pred -= delta;
  } else {
    state.pred += delta;
  }
  if (state.pred > 32767) state.pred = 32767;
  else if (state.pred < -32768) state.pred = -32768;

  state.idx += INDEX_TABLE[nibble & 0x0f];
  if (state.idx < 0) state.idx = 0;
  else if (state.idx > 88) state.idx = 88;

  return state.pred / 32768;
}

class PulsyxProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.capacity = Math.ceil(sampleRate * 2.0);
    this.ringL = new Float32Array(this.capacity);
    this.ringR = new Float32Array(this.capacity);
    this.readPos = 0;
    this.readFrac = 0.0;
    this.writePos = 0;
    this.available = 0;

    this.adaptive = true;
    this.minTargetMs = 40;
    this.maxTargetMs = 400;
    this.effectiveTargetMs = 40;
    this.targetFrames = Math.round((this.effectiveTargetMs / 1000) * sampleRate);
    this.ewmaFill = this.targetFrames;
    this.rate = 1.0;
    this.priming = true;
    this.inSilence = false;

    this.lastArrivalSec = -1;
    this.jitterPeakMs = 0;
    this.maxGapSinceTelemetryMs = 0;
    this.lastUnderrunSec = -999;
    this.recentUnderruns = 0;
    this.underrunCooldownSec = 4.0;
    this.wasSilentOnLastPacket = true;

    this.plcLen = Math.max(128, Math.round(sampleRate * 0.010));
    this.plcHistL = new Float32Array(this.plcLen);
    this.plcHistR = new Float32Array(this.plcLen);
    this.plcWritePos = 0;
    this.plcValid = 0;
    this.plcActive = false;
    this.plcStartPos = 0;
    this.plcPlayed = 0;
    this.resumeBlendTotal = Math.max(32, Math.round(sampleRate * 0.002));
    this.resumeBlendLeft = 0;
    this.resumeFromL = 0;
    this.resumeFromR = 0;

    this.fadeInSamples = Math.max(32, Math.round(sampleRate * 0.005));
    this.fadeInLeft = 0;
    this.xfadeL = new Float32Array(256);
    this.xfadeR = new Float32Array(256);
    this.xfadeTotal = 0;
    this.xfadeLeft = 0;

    this.lastL = 0;
    this.lastR = 0;
    this.underruns = 0;
    this.overflows = 0;
    this.renderCount = 0;

    this.waveBuf = new Float32Array(64);
    this.scratchL = new Float32Array(4096);
    this.scratchR = new Float32Array(4096);

    this.port.onmessage = (event) => {
      const msg = event.data;
      if (msg instanceof ArrayBuffer) {
        this.ingestPacket(msg);
      } else if (msg && msg.type === 'pcm_f32') {
        const left = msg.left;
        const right = msg.right || left;
        const count = left.length;
        if (count > 0) {
          const fromBeforeSilence = !!msg.fromBeforeSilence;
          if (!fromBeforeSilence) {
            this.inSilence = false;
          }
          if (count > this.scratchL.length) {
            this.scratchL = new Float32Array(count);
            this.scratchR = new Float32Array(count);
          }
          this.scratchL.set(left);
          this.scratchR.set(right);
          this.pushSamples(count, fromBeforeSilence);
        }
      } else if (msg && msg.type === 'config') {
        if (typeof msg.adaptive === 'boolean') {
          this.adaptive = msg.adaptive;
        }
        const rawFloor = msg.minTargetMs !== undefined ? msg.minTargetMs : msg.targetLatencyMs;
        if (rawFloor !== undefined) {
          this.minTargetMs = Math.max(15, Math.min(400, Number(rawFloor) || 40));
        }
        if (msg.maxTargetMs !== undefined) {
          this.maxTargetMs = Math.max(
            this.minTargetMs,
            Math.min(600, Number(msg.maxTargetMs) || 400)
          );
        } else {
          this.maxTargetMs = Math.max(this.minTargetMs, this.maxTargetMs);
        }
        if (!this.adaptive) {
          this.effectiveTargetMs = this.minTargetMs;
        } else {
          this.effectiveTargetMs = Math.max(
            this.minTargetMs,
            Math.min(this.maxTargetMs, this.effectiveTargetMs)
          );
        }
        this.targetFrames = Math.round((this.effectiveTargetMs / 1000) * sampleRate);
      } else if (msg && msg.type === 'network_hint') {
        if (this.adaptive) {
          const bump = Math.max(
            this.minTargetMs,
            Math.min(this.maxTargetMs, Number(msg.floorBumpMs) || 70)
          );
          if (bump > this.effectiveTargetMs) {
            this.effectiveTargetMs = bump;
            this.targetFrames = Math.round((this.effectiveTargetMs / 1000) * sampleRate);
          }
          const nowSec = typeof currentTime === 'number' ? currentTime : 0;
          this.lastUnderrunSec = Math.max(this.lastUnderrunSec, nowSec - 2.0);
        }
      } else if (msg && msg.type === 'reset') {
        this.resetBuffer();
      }
    };
  }

  resetBuffer() {
    this.readPos = 0;
    this.readFrac = 0.0;
    this.writePos = 0;
    this.available = 0;
    this.priming = true;
    this.inSilence = false;
    this.rate = 1.0;
    this.effectiveTargetMs = this.minTargetMs;
    this.targetFrames = Math.round((this.effectiveTargetMs / 1000) * sampleRate);
    this.ewmaFill = this.targetFrames;
    this.lastArrivalSec = -1;
    this.jitterPeakMs = 0;
    this.maxGapSinceTelemetryMs = 0;
    this.lastUnderrunSec = -999;
    this.recentUnderruns = 0;
    this.underrunCooldownSec = 4.0;
    this.wasSilentOnLastPacket = true;
    this.plcWritePos = 0;
    this.plcValid = 0;
    this.plcActive = false;
    this.plcStartPos = 0;
    this.plcPlayed = 0;
    this.resumeBlendLeft = 0;
    this.fadeInLeft = 0;
    this.xfadeTotal = 0;
    this.xfadeLeft = 0;
    this.lastL = 0;
    this.lastR = 0;
    this.underruns = 0;
    this.overflows = 0;
  }

  pushSamples(count, fromBeforeSilence = false) {
    if (count <= 0) return;

    if (!fromBeforeSilence) {
      const nowSec = typeof currentTime === 'number' ? currentTime : 0;
      const pktMs = (count / sampleRate) * 1000;
      if (!this.wasSilentOnLastPacket && this.lastArrivalSec >= 0) {
        const deltaMs = Math.max(0, (nowSec - this.lastArrivalSec) * 1000);
        const delaySpikeMs = Math.max(0, deltaMs - pktMs);
        if (deltaMs > this.maxGapSinceTelemetryMs) {
          this.maxGapSinceTelemetryMs = deltaMs;
        }
        const maxJitter = Math.max(40, this.maxTargetMs - this.minTargetMs);
        if (delaySpikeMs > this.jitterPeakMs) {
          const stepped = Math.min(delaySpikeMs, this.jitterPeakMs + 60);
          this.jitterPeakMs = Math.min(maxJitter, this.jitterPeakMs * 0.45 + stepped * 0.55);
        } else {
          this.jitterPeakMs = Math.max(0, this.jitterPeakMs - (pktMs / 1000) * 14.0);
        }
      }
      this.lastArrivalSec = nowSec;
      this.wasSilentOnLastPacket = false;

      if (this.adaptive) {
        const desired = Math.min(
          this.maxTargetMs,
          Math.max(this.minTargetMs, this.minTargetMs + this.jitterPeakMs * 1.25)
        );
        if (desired > this.effectiveTargetMs) {
          this.effectiveTargetMs = this.effectiveTargetMs * 0.65 + desired * 0.35;
        } else {
          const cleanSec = nowSec - this.lastUnderrunSec;
          if (cleanSec >= this.underrunCooldownSec) {
            if (cleanSec >= 30.0) {
              this.recentUnderruns = 0;
              this.underrunCooldownSec = 4.0;
            }
            const decayPerSec = cleanSec >= 30.0 ? 12.0 : 5.0;
            this.effectiveTargetMs = Math.max(
              desired,
              this.effectiveTargetMs - (pktMs / 1000) * decayPerSec
            );
          }
        }
        this.targetFrames = Math.round((this.effectiveTargetMs / 1000) * sampleRate);
      }
    }

    const cap = this.capacity;
    if (this.available + count > cap) {
      const drop = this.available + count - cap;
      this.readPos = (this.readPos + drop) % cap;
      this.available -= drop;
      this.readFrac = 0.0;
      this.overflows++;
    }

    for (let i = 0; i < count; i++) {
      this.ringL[this.writePos] = this.scratchL[i];
      this.ringR[this.writePos] = this.scratchR[i];
      this.writePos = (this.writePos + 1) % cap;
    }
    this.available += count;

    const dynamicExcess = Math.round(
      (Math.max(160, this.effectiveTargetMs * 1.5) / 1000) * sampleRate
    );
    if (!this.priming && this.available > this.targetFrames + dynamicExcess) {
      const maxSafe = Math.floor((this.available - 2) / Math.max(1.0, this.rate));
      const xfadeLen = Math.max(0, Math.min(240, maxSafe, this.xfadeL.length));
      let xPos = this.readFrac;
      for (let i = 0; i < xfadeLen; i++) {
        const intIdx = Math.floor(xPos);
        const frac = xPos - intIdx;
        const idx0 = (this.readPos + intIdx) % cap;
        const idx1 = (idx0 + 1) % cap;
        this.xfadeL[i] = this.ringL[idx0] * (1 - frac) + this.ringL[idx1] * frac;
        this.xfadeR[i] = this.ringR[idx0] * (1 - frac) + this.ringR[idx1] * frac;
        xPos += this.rate;
      }
      this.xfadeTotal = xfadeLen;
      this.xfadeLeft = xfadeLen;

      const landTarget = Math.min(
        this.available,
        this.targetFrames + Math.round(0.015 * sampleRate)
      );
      const jump = this.available - landTarget;
      this.readPos = (this.readPos + jump) % cap;
      this.available -= jump;
      this.readFrac = 0.0;
      this.ewmaFill = this.available;
      this.overflows++;
    }
  }

  ingestPacket(buffer) {
    if (buffer.byteLength < HEADER_LEN) return;
    const u8 = new Uint8Array(buffer);
    if (u8[0] !== PACKET_MAGIC || u8[1] !== PACKET_VERSION) return;

    const view = new DataView(buffer);
    const payloadType = u8[2];
    const channels = u8[3];
    if (channels !== 1 && channels !== 2) return;

    if (payloadType === PAYLOAD_SILENCE) {
      this.inSilence = true;
      this.wasSilentOnLastPacket = true;
      this.lastArrivalSec = -1;
      this.plcActive = false;
      this.plcPlayed = 0;
      return;
    }

    this.inSilence = false;
    let count = 0;

    if (payloadType === PAYLOAD_PCM16) {
      const payloadBytes = buffer.byteLength - HEADER_LEN;
      const bytesPerFrame = channels * 2;
      count = Math.floor(payloadBytes / bytesPerFrame);
      if (count > this.scratchL.length) {
        this.scratchL = new Float32Array(count);
        this.scratchR = new Float32Array(count);
      }
      let off = HEADER_LEN;
      if (channels === 2) {
        for (let i = 0; i < count; i++) {
          this.scratchL[i] = view.getInt16(off, true) / 32768;
          this.scratchR[i] = view.getInt16(off + 2, true) / 32768;
          off += 4;
        }
      } else {
        for (let i = 0; i < count; i++) {
          const s = view.getInt16(off, true) / 32768;
          this.scratchL[i] = s;
          this.scratchR[i] = s;
          off += 2;
        }
      }
      this.pushSamples(count);
      return;
    }

    if (payloadType === PAYLOAD_ADPCM) {
      if (buffer.byteLength < HEADER_LEN + 2) return;
      count = view.getUint16(HEADER_LEN, true);
      if (count === 0) return;
      if (count > this.scratchL.length) {
        this.scratchL = new Float32Array(count);
        this.scratchR = new Float32Array(count);
      }

      let off = HEADER_LEN + 2;
      if (channels === 2) {
        if (buffer.byteLength < off + 8 + (count - 1)) return;
        const stL = { pred: view.getInt16(off, true), idx: Math.min(88, u8[off + 2]) };
        const stR = { pred: view.getInt16(off + 4, true), idx: Math.min(88, u8[off + 6]) };
        off += 8;

        this.scratchL[0] = stL.pred / 32768;
        this.scratchR[0] = stR.pred / 32768;

        for (let i = 1; i < count; i++) {
          const b = u8[off + i - 1];
          this.scratchL[i] = decodeAdpcmNibble(b & 0x0f, stL);
          this.scratchR[i] = decodeAdpcmNibble((b >> 4) & 0x0f, stR);
        }
      } else {
        if (buffer.byteLength < off + 4 + Math.ceil((count - 1) / 2)) return;
        const st = { pred: view.getInt16(off, true), idx: Math.min(88, u8[off + 2]) };
        off += 4;

        const s0 = st.pred / 32768;
        this.scratchL[0] = s0;
        this.scratchR[0] = s0;

        let idx = 1;
        let byteIdx = 0;
        while (idx < count) {
          const b = u8[off + byteIdx++];
          const s1 = decodeAdpcmNibble(b & 0x0f, st);
          this.scratchL[idx] = s1;
          this.scratchR[idx] = s1;
          idx++;
          if (idx < count) {
            const s2 = decodeAdpcmNibble((b >> 4) & 0x0f, st);
            this.scratchL[idx] = s2;
            this.scratchR[idx] = s2;
            idx++;
          }
        }
      }
      this.pushSamples(count);
    }
  }

  process(_inputs, outputs) {
    const output = outputs[0];
    const outL = output[0];
    const outR = output[1] || output[0];
    const frames = outL.length;

    if (this.priming) {
      const minFrames = Math.round((this.minTargetMs / 1000) * sampleRate);
      const reprimeFrames = Math.min(
        this.targetFrames,
        Math.round(0.14 * sampleRate),
        Math.max(
          minFrames,
          Math.round(0.03 * sampleRate),
          Math.round(this.targetFrames * 0.6)
        )
      );
      if (this.available >= reprimeFrames && !this.inSilence) {
        const maxPrimeAvail = Math.max(reprimeFrames, this.targetFrames + Math.round(0.030 * sampleRate));
        if (this.available > maxPrimeAvail) {
          const keepFrames = Math.max(reprimeFrames, this.targetFrames);
          const skip = this.available - keepFrames;
          this.readPos = (this.readPos + skip) % this.capacity;
          this.available -= skip;
        }
        this.priming = false;
        this.ewmaFill = this.available;
        this.readFrac = 0.0;
        this.xfadeLeft = 0;
        this.fadeInLeft = this.fadeInSamples;
      } else {
        for (let i = 0; i < frames; i++) {
          this.lastL *= 0.92;
          this.lastR *= 0.92;
          outL[i] = this.lastL;
          outR[i] = this.lastR;
        }
        this.emitTelemetry(outL, outR);
        return true;
      }
    }

    // Two-zone EWMA buffer controller: imperceptible ±0.8% near target, smooth +2.5% / -1.5% on bursts/refills
    const effectiveAvail = Math.max(0, this.available - this.readFrac);
    this.ewmaFill = this.ewmaFill * 0.98 + effectiveAvail * 0.02;
    const errorFrames = this.ewmaFill - this.targetFrames;
    const deadband = this.targetFrames * 0.35;
    let targetRate;
    if (Math.abs(errorFrames) <= deadband) {
      targetRate = 1.0 + Math.max(-0.008, Math.min(0.008, errorFrames * 0.00001));
    } else if (errorFrames > 0) {
      targetRate = 1.0 + Math.min(0.025, errorFrames * 0.000018);
    } else {
      targetRate = 1.0 - Math.min(0.015, (-errorFrames) * 0.000012);
    }
    this.rate = this.rate * 0.9 + targetRate * 0.1;

    const cap = this.capacity;
    const needed = Math.ceil(this.readFrac + frames * this.rate) + 2;

    if (this.available < needed) {
      if (!this.inSilence && this.plcValid >= frames && this.plcPlayed < this.plcLen) {
        // Micro-PLC (~10 ms): tapered continuation of recent waveform cycle instead of hard blackout
        if (!this.plcActive) {
          this.plcActive = true;
          this.plcStartPos = (this.plcWritePos - this.plcValid + this.plcLen) % this.plcLen;
          this.plcPlayed = 0;
        }
        for (let i = 0; i < frames; i++) {
          const pIdx = (this.plcStartPos + this.plcPlayed + i) % this.plcLen;
          const progress = Math.min(1, (this.plcPlayed + i) / this.plcLen);
          const env = 0.5 * (1 + Math.cos(Math.PI * progress));
          const sL = this.plcHistL[pIdx] * env;
          const sR = this.plcHistR[pIdx] * env;
          outL[i] = sL;
          outR[i] = sR;
          this.lastL = sL;
          this.lastR = sR;
        }
        this.plcPlayed += frames;
        this.emitTelemetry(outL, outR);
        return true;
      }

      if (!this.inSilence) {
        this.underruns++;
        const nowSec = typeof currentTime === 'number' ? currentTime : 0;
        if (nowSec - this.lastUnderrunSec <= 30.0) {
          this.recentUnderruns = Math.min(6, this.recentUnderruns + 1);
        } else {
          this.recentUnderruns = 1;
        }
        this.lastUnderrunSec = nowSec;
        this.underrunCooldownSec = Math.min(20.0, 4.0 + (this.recentUnderruns - 1) * 4.0);
        if (this.adaptive) {
          const bump = Math.min(50, Math.max(15, this.effectiveTargetMs * 0.25));
          this.effectiveTargetMs = Math.min(
            this.maxTargetMs,
            Math.max(this.minTargetMs, this.effectiveTargetMs + bump)
          );
          this.targetFrames = Math.round((this.effectiveTargetMs / 1000) * sampleRate);
        }
      }
      this.priming = true;
      this.plcActive = false;
      this.plcPlayed = 0;
      this.readFrac = 0.0;
      this.xfadeLeft = 0;
      this.fadeInLeft = 0;
      for (let i = 0; i < frames; i++) {
        this.lastL *= 0.9;
        this.lastR *= 0.9;
        outL[i] = this.lastL;
        outR[i] = this.lastR;
      }
      this.emitTelemetry(outL, outR);
      return true;
    }

    if (this.plcActive) {
      this.plcActive = false;
      this.plcPlayed = 0;
      this.resumeFromL = this.lastL;
      this.resumeFromR = this.lastR;
      this.resumeBlendLeft = this.resumeBlendTotal;
    }

    let pos = this.readFrac;
    for (let i = 0; i < frames; i++) {
      const intIdx = Math.floor(pos);
      const frac = pos - intIdx;
      const idx0 = (this.readPos + intIdx) % cap;
      const idx1 = (idx0 + 1) % cap;

      let sL = this.ringL[idx0] * (1 - frac) + this.ringL[idx1] * frac;
      let sR = this.ringR[idx0] * (1 - frac) + this.ringR[idx1] * frac;

      if (this.xfadeLeft > 0) {
        const xIdx = this.xfadeTotal - this.xfadeLeft;
        const alpha = (xIdx + 1) / this.xfadeTotal;
        sL = this.xfadeL[xIdx] * (1 - alpha) + sL * alpha;
        sR = this.xfadeR[xIdx] * (1 - alpha) + sR * alpha;
        this.xfadeLeft--;
      }

      if (this.resumeBlendLeft > 0) {
        const alpha = (this.resumeBlendTotal - this.resumeBlendLeft + 1) / this.resumeBlendTotal;
        sL = this.resumeFromL * (1 - alpha) + sL * alpha;
        sR = this.resumeFromR * (1 - alpha) + sR * alpha;
        this.resumeBlendLeft--;
      }

      if (this.fadeInLeft > 0) {
        const gain = (this.fadeInSamples - this.fadeInLeft + 1) / this.fadeInSamples;
        sL *= gain;
        sR *= gain;
        this.fadeInLeft--;
      }

      outL[i] = sL;
      outR[i] = sR;
      this.lastL = sL;
      this.lastR = sR;
      this.plcHistL[this.plcWritePos] = sL;
      this.plcHistR[this.plcWritePos] = sR;
      this.plcWritePos = (this.plcWritePos + 1) % this.plcLen;
      if (this.plcValid < this.plcLen) this.plcValid++;
      pos += this.rate;
    }

    const consumed = Math.floor(pos);
    this.readFrac = pos - consumed;
    this.readPos = (this.readPos + consumed) % cap;
    this.available = Math.max(0, this.available - consumed);

    this.emitTelemetry(outL, outR);
    return true;
  }

  emitTelemetry(outL, outR) {
    this.renderCount++;
    if (this.renderCount % 15 !== 0) return;

    let sumL = 0;
    let sumR = 0;
    const step = Math.max(1, Math.floor(outL.length / 64));
    for (let i = 0; i < outL.length; i++) {
      sumL += outL[i] * outL[i];
      sumR += outR[i] * outR[i];
    }
    for (let i = 0; i < 64; i++) {
      const idx = Math.min(outL.length - 1, i * step);
      this.waveBuf[i] = (outL[idx] + outR[idx]) * 0.5;
    }

    const maxGap = Math.round(this.maxGapSinceTelemetryMs);
    this.maxGapSinceTelemetryMs = 0;

    this.port.postMessage({
      type: 'telemetry',
      bufferMs: (Math.max(0, this.available - this.readFrac) / sampleRate) * 1000,
      underruns: this.underruns,
      overflows: this.overflows,
      effectiveTargetMs: Math.round(this.effectiveTargetMs),
      jitterPeakMs: Math.round(this.jitterPeakMs),
      maxArrivalGapMs: maxGap,
      adaptive: this.adaptive,
      rmsL: Math.sqrt(sumL / outL.length),
      rmsR: Math.sqrt(sumR / outR.length),
      waveform: Array.from(this.waveBuf),
    });
  }
}

registerProcessor('pulsyx-processor', PulsyxProcessor);
