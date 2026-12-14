# Changelog

All notable changes to **DeepVoice Studio** are documented in this file.

## [0.1.1] — 2026-12-14

### Fixed
- **Mobile PWA Voice Upload (`413 Payload Too Large` on PC transfer):** Moved `DefaultBodyLimit::max(4096)` from the outer Axum router onto `/api/pair` only (`DefaultBodyLimit::disable()` on outer router), unblocking `POST /api/voice/upload` (up to `25 MiB` WAVs) so mobile recordings transfer to `SingleVoiceovers/`, run through the desktop DSP chain, and index immediately.
- **Mobile PWA Service Worker & Origin Resilience:** Bumped service-worker cache (`deepvoice-pwa-v2`) and resolved uploads against `browser_origin()` so Quick Tunnel URL changes never strand paired sessions.
- **Initial Word Onset & Word-Ending Retention:** Added `30 ms` `input` lookahead to `Focus` and `Earphone` and tuned thresholds (`-15.6 dB` Focus, `240 ms` hold) so initial consonants (*"Hello"*) and soft word endings are preserved.
- **0 ms Blowing-Air Onset Suppression:** Added raw `self.dry` `air_onset` detection for immediate wind and broadband blowing attenuation from `0 ms`.
- **AI Cancellation & Profile Naturalness:** Removed double-suppression in `Cleanup` when `DeepFilterNet3` is active, tuned `atten_lim` to `24 dB`, and aligned AI presets to `Off (0%) · Light (45%) · Balanced (65%) · Strong (85%) · Maximum (100%)`.
- **Separate Input / Output Device Routing:** Added independent Output device selection (`#outSelect`) for Live Monitor, Test Mic, and Take Preview (`cpal` WAV playback), plus `localStorage` device persistence.
- **Instant Start / Stop / Test Mic Controls:** Immediate UI state transitions (`Starting…` / `Stopping…`) on first click.

### Added
- **Mobile PWA Studio Voice Recorder:** Cross-browser WebAudio PCM WAV recorder (`recorder.js` + Leptos WASM UI) with Just-In-Time mic permission, live RMS level meter, timer, Pause/Resume, Cancel, and Stop & Save.
- **System-Wide Virtual Mic Routing:** Independent `1.0×` broadcast virtual mic output (`BlackHole 2ch` on macOS, `PipeWire` `Audio/Source/Virtual` on Linux).
- **Smooth Voice (Subtle AutoTune):** Real-time YIN `F0` pitch tracker + voiced-only overlap-add pitch stabilizer (`±15 cent` humanize deadzone) for cold or hoarse voices.

---

## [0.1.0] — 2026-12-14

### Added
- **Pure-Rust Real-Time DSP Engine:** `cpal` 0.18 capture -> `rtrb` lock-free ring -> dedicated DSP OS thread with `triple_buffer` live parameters and `wide::f32x8` SIMD 8-band parametric EQ.
- **Neural Denoise & Cleanup:** Embedded `DeepFilterNet3` (`deep-filter-rt`) + `RNNoise` (`nnnoiseless`) VAD, `rubato` FFT resampler, `Voice Focus` proximity gate, `Earphone` low-band cleanup, `HysteresisGate`, `SoftKneeCompressor`, `SubWarmthExciter`, and `4 ms` `LookaheadLimiter`.
- **Recording Workflows & Mastering:** Project (multi-chunk `project.json`) and Single Voiceover 24-bit WAV recording, Test Mic 15s loopback, live retake marking (`R`), and offline `whisper-cli` + `ffmpeg` auto-pace mastering.
- **Mobile Companion PWA (Read-Only):** Cloudflare Quick Tunnel QR pairing with BLAKE3 device fingerprinting and browser playback of desktop voiceovers.
