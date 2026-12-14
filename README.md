<div align="center">

# DeepVoice Studio

**Native Studio-Quality Microphone DSP & Broadcast Voiceover Recorder for macOS & Linux**

Pure Rust (`wide::f32x8` SIMD + lock-free `rtrb` + `triple_buffer` + Tokio Actor) · Tauri 3.0 · Embedded `DeepFilterNet3` + `RNNoise` · Mobile Companion PWA

[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-10b981)](#setup-from-scratch)
[![Rust](https://img.shields.io/badge/rust-1.95%2B-orange)](#prerequisites)
[![Tauri](https://img.shields.io/badge/tauri-3.0%20alpha-blue)](#setup-from-scratch)

</div>

---

## Why DeepVoice Studio?

Hardware-free broadcast microphone suites like SteelSeries Sonar are Windows-only. **DeepVoice Studio** brings a low-latency, offline, pure-Rust neural + SIMD studio microphone chain to **macOS and Linux**—built for both **live virtual-mic calls/streaming** and **24-bit multi-chunk voiceover production**.

### Key Capabilities

| Feature | What It Does |
|---|---|
| **Neural AI Denoise + 0 ms Airflow Guard** | Embedded `DeepFilterNet3` (`24 dB` attenuation limit for natural vocal warmth) + `RNNoise` VAD, paired with `0 ms` blowing-air onset suppression and `30 ms` input lookahead so initial letters (*"Hello"*) and soft word endings are never clipped. |
| **Sonar-Inspired AI Presets** | **Off (0%) · Light (45%) · Balanced (65% default) · Strong (85%) · Maximum (100%)** plus 18 tonal profiles (`Clean Studio`, `Deep Voice`, `Broadcast High/Low`, `Podcast Warm`, `Documentary Dark`, `Noisy Room`, `Custom`, etc.). |
| **Smooth Voice (Subtle AutoTune)** | Real-time YIN `F0` pitch tracker (`75–360 Hz`) + voiced-only overlap-add pitch stabilizer with a `±15 cent` humanize deadzone to smooth cold/hoarse pitch jitter without robotic artifacts. |
| **Separate Input, Output & Virtual Mic** | Independently select your **Input Microphone**, **Output Device** (used across Live Monitor, Test Mic, and Take Preview), and **Virtual Mic** (`BlackHole 2ch` on macOS / `PipeWire` `Audio/Source/Virtual` on Linux) for Discord, Zoom, OBS, and Meet. |
| **Non-Destructive Retakes & Auto-Pace** | Mark retakes live (`R`), strip fillers/repeated fragments, and optionally match `150 WPM` or `130 WPM` pacing offline via local `whisper-cli` + `ffmpeg` (`_mastered.wav` + `_analysis.json`). |
| **Mobile Companion PWA** | Rust/Leptos WASM web app served over an ephemeral Cloudflare Quick Tunnel (`Phone QR`): record voiceovers from iOS Safari or Android Chrome, process them through the desktop DeepVoice DSP chain, and play them back over Wi-Fi. |

---

## Real-Time DSP Architecture

```text
[OS Mic / cpal 0.18]
   │  (Zero-alloc real-time callback -> mono f32)
   ▼
[Lock-free SPSC Ring Buffer (rtrb)]
   │
   ▼
[Dedicated DSP OS Thread (std::thread::spawn)]
   ├─ 48 kHz FFT Resampler (rubato) -> DeepFilterNet3 (24 dB atten_lim) + RNNoise VAD
   ├─ 0 ms Blowing-Air Onset Guard + 30 ms Input Lookahead (protects word onsets & endings)
   ├─ Earphone Low-Band Cleanup + Voice Focus Proximity Gate
   ├─ Input Gain Trim + Adaptive Breath Cleanup (non-doubled when AI is active)
   ├─ Smooth Voice (YIN F0 Pitch Stabilizer) + Hysteresis Noise Gate (manual mode)
   ├─ 8-Band SIMD Parametric EQ (wide::f32x8 pipelined biquads, 0.146 ms latency)
   ├─ Soft-Knee Compressor + Sub-Harmonic Chest Warmth Exciter (< 185 Hz)
   ├─ 4 ms Lookahead Brickwall Limiter (-1.0 dBFS ceiling + SIMD safety clamp)
   │
   ├──► Live Monitor (cpal output @ 0.35x headroom -> selected Output Device)
   ├──► System Virtual Mic (cpal output @ 1.0x broadcast level -> BlackHole / PipeWire)
   ├──► [watch::Sender<MeterSnapshot>] ──► Tokio 30 FPS Emitter ──► Tauri 3.0 UI
   └──► [rtrb Disk Ring] ──► spawn_blocking ──► 24-bit WAV + optional _raw.wav
```

---

## Setup From Scratch

### Prerequisites

1. **Rust Toolchain (`1.95+`) & WASM target** (required for Tauri 3.0 Alpha and the Mobile PWA):
   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   rustup update stable
   rustup target add wasm32-unknown-unknown
   ```
2. **Tauri 3.0 CLI & Trunk** (pure Rust — zero Node.js/npm required to build the app):
   ```sh
   cargo install tauri-cli --version "^3.0.0-alpha" --locked
   cargo install trunk --locked
   ```
3. **Platform System Dependencies**:
   - **macOS**:
     ```sh
     xcode-select --install
     ```
   - **Linux (Debian/Ubuntu)**:
     ```sh
     sudo apt update
     sudo apt install -y libwebkit2gtk-4.1-dev libasound2-dev libssl-dev libgtk-3-dev pipewire-utils
     ```
4. **Optional Companion Tools** (install only what you use):
   - **Virtual Mic on macOS** (for Discord / Zoom / OBS):
     ```sh
     brew install blackhole-2ch
     ```
   - **Phone QR Mobile PWA Sharing**:
     ```sh
     brew install cloudflared   # macOS (or install cloudflared on Linux)
     ```
   - **Offline Auto-Pace & Retake Mastering** (macOS Homebrew paths `/opt/homebrew/bin/whisper-cli`, `/opt/homebrew/bin/ffmpeg`):
     ```sh
     brew install whisper-cpp ffmpeg
     mkdir -p ~/.cache/whisper-cpp
     curl -L -o ~/.cache/whisper-cpp/ggml-base.en.bin \
       https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin
     ```

### Clone, Build & Run

```sh
git clone https://github.com/Gaurav-Wankhede/DeepVoice-Studio.git
cd DeepVoice-Studio

# 1. Build Mobile PWA CSS & WASM bundle (also runs automatically in `cargo tauri dev/build`)
cd mobile-companion/css-builder && cargo run --release && cd ../ui && trunk build --release
cd ../..

# 2. Run in development mode
cargo tauri dev

# 3. Build optimized production app (.app / .dmg on macOS, .AppImage/.deb on Linux)
cargo tauri build
```

On **macOS**, install the built bundle into `/Applications`:
```sh
ditto "src-tauri/target/release/bundle/macos/DeepVoice Studio.app" "/Applications/DeepVoice Studio.app"
open "/Applications/DeepVoice Studio.app"
```

---

## Default Output Structure

All recordings default to `~/Documents/DeepVoiceStudio` (editable in Settings):

```text
DeepVoiceStudio/
├── Projects/
│   └── my-documentary-ep01/
│       ├── project.json          # Metadata manifest
│       ├── chunk_001.wav         # 24-bit PCM, native sample rate, processed
│       ├── chunk_001_raw.wav     # (Optional) Untouched raw mic backup
│       └── chunk_002.wav
└── SingleVoiceovers/
    ├── vo_20261213_162010.wav
    └── mobile_20261214_163000.wav
```

## Keyboard Shortcuts

- `Space` — Start / Stop Recording (when not typing in a text field)
- `R` — Mark Retake while recording
- `B` — Toggle DSP Bypass (Raw vs. Deep Voice live A/B comparison)

## Verification & Tests

```sh
# Rust DSP, audio, mastering, project, and sharing tests
cargo test --manifest-path src-tauri/Cargo.toml

# Static lint check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets

# UI state & parameter propagation test (requires Node.js)
node --test tests/dashboard.cjs
```
