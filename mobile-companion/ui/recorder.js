(() => {
  let ctx = null;
  let stream = null;
  let source = null;
  let analyser = null;
  let processor = null;
  let chunks = [];
  let totalSamples = 0;
  let paused = false;
  let recording = false;
  let timeDomain = null;

  function cleanup() {
    recording = false;
    paused = false;
    if (processor) {
      processor.onaudioprocess = null;
      try { processor.disconnect(); } catch {}
      processor = null;
    }
    if (source) {
      try { source.disconnect(); } catch {}
      source = null;
    }
    if (analyser) {
      try { analyser.disconnect(); } catch {}
      analyser = null;
    }
    if (stream) {
      for (const t of stream.getTracks()) t.stop();
      stream = null;
    }
    timeDomain = null;
  }

  function encodeWav16(pcmChunks, sampleCount, sampleRate) {
    const buf = new ArrayBuffer(44 + sampleCount * 2);
    const view = new DataView(buf);
    const writeStr = (off, s) => {
      for (let i = 0; i < s.length; i++) view.setUint8(off + i, s.charCodeAt(i));
    };
    writeStr(0, "RIFF");
    view.setUint32(4, 36 + sampleCount * 2, true);
    writeStr(8, "WAVE");
    writeStr(12, "fmt ");
    view.setUint32(16, 16, true);
    view.setUint16(20, 1, true);
    view.setUint16(22, 1, true);
    view.setUint32(24, sampleRate, true);
    view.setUint32(28, sampleRate * 2, true);
    view.setUint16(32, 2, true);
    view.setUint16(34, 16, true);
    writeStr(36, "data");
    view.setUint32(40, sampleCount * 2, true);
    let offset = 44;
    for (const chunk of pcmChunks) {
      for (let i = 0; i < chunk.length; i++) {
        const s = Math.max(-1, Math.min(1, chunk[i]));
        view.setInt16(offset, s < 0 ? s * 32768 : s * 32767, true);
        offset += 2;
      }
    }
    return new Uint8Array(buf);
  }

  window.deepvoiceRecorder = {
    async start() {
      cleanup();
      if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) {
        throw new Error("Microphone capture requires HTTPS or localhost.");
      }
      const AudioCtx = window.AudioContext || window.webkitAudioContext;
      if (!AudioCtx) throw new Error("Web Audio API is unavailable in this browser.");
      if (!ctx) ctx = new AudioCtx();
      if (ctx.state === "suspended") await ctx.resume();

      stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
          channelCount: 1,
        },
      });
      chunks = [];
      totalSamples = 0;
      paused = false;
      recording = true;

      source = ctx.createMediaStreamSource(stream);
      analyser = ctx.createAnalyser();
      analyser.fftSize = 256;
      timeDomain = new Float32Array(analyser.fftSize);
      processor = ctx.createScriptProcessor(4096, 1, 1);
      processor.onaudioprocess = (e) => {
        if (!recording || paused) return;
        const input = e.inputBuffer.getChannelData(0);
        chunks.push(new Float32Array(input));
        totalSamples += input.length;
      };
      source.connect(analyser);
      analyser.connect(processor);
      processor.connect(ctx.destination);
      return ctx.sampleRate;
    },
    pause() {
      if (recording) paused = true;
    },
    resume() {
      if (recording) paused = false;
    },
    cancel() {
      cleanup();
      chunks = [];
      totalSamples = 0;
    },
    stop() {
      const sampleRate = ctx ? ctx.sampleRate : 48000;
      const captured = chunks;
      const count = totalSamples;
      cleanup();
      chunks = [];
      totalSamples = 0;
      if (count < sampleRate * 0.2) {
        throw new Error("Speak for at least a moment before stopping.");
      }
      return encodeWav16(captured, count, sampleRate);
    },
    level() {
      if (!recording || paused || !analyser || !timeDomain) return 0;
      analyser.getFloatTimeDomainData(timeDomain);
      let sum = 0;
      for (let i = 0; i < timeDomain.length; i++) sum += timeDomain[i] * timeDomain[i];
      const rms = Math.sqrt(sum / timeDomain.length);
      return Math.max(0, Math.min(1, (20 * Math.log10(Math.max(rms, 1e-5)) + 60) / 54));
    },
    elapsedSec() {
      if (!recording || !ctx) return 0;
      return totalSamples / ctx.sampleRate;
    },
  };
})();
