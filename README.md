<div align="center">

# DeepVoice Studio

**Make Any Microphone Sound Like a Recording Studio — on Mac & Linux**

Remove room noise, block blowing air, smooth out raspy voice days, and record crystal-clear voiceovers or live calls—100% offline on your own computer.

[![Platform](https://img.shields.io/badge/Works%20On-macOS%20%7C%20Linux-10b981)](#getting-started)
[![Version](https://img.shields.io/badge/Version-0.1.1-blue)](CHANGELOG.md)
[![Privacy](https://img.shields.io/badge/Privacy-100%25%20Offline-10b981)](#why-deepvoice-studio)

</div>

---

## Why DeepVoice Studio?

Great voice software like **SteelSeries Sonar** is **Windows-only**. If you record podcasts, YouTube videos, courses, or take calls on a **Mac or Linux**, you usually have to buy expensive hardware or fight complicated audio plugins.

> **Using Windows?** Check out [SteelSeries Sonar](https://steelseries.com/gg/sonar) — it's what inspired DeepVoice Studio! DeepVoice Studio is built specifically to bring that same studio-mic experience to **macOS and Linux**.

**DeepVoice Studio gives you one clean window that fixes your voice automatically:**

- **Removes Background Noise Without Robot Voice** — Clears away fans, AC hum, keyboard clicks, and room noise while keeping your natural tone (`Balanced 65%` by default).
- **Stops Blowing Air Immediately** — Blocks breath puffs and wind noise right from the first millisecond.
- **Never Cuts Off the Start or End of Words** — Keeps soft opening letters (like the *"H"* in *"Hello"*) and quiet word endings clear and natural.
- **Smooths Out Cold or Hoarse Voices** — Turn up **Smooth Voice (AutoTune)** in **Tune** when your voice feels rough or tired.
- **Use Different Mic & Headphones** — Pick your microphone on the left dropdown and your headphones/speakers on the right dropdown. Both **Test Mic** and **Playback** play through your chosen headphones.
- **Use Your Studio Voice in Zoom, Discord & OBS** — Turn on **Virtual Mic** so any call or streaming app on your computer gets your cleaned-up voice live.
- **Record From Your Phone** — Click **Phone QR**, scan the code with your phone camera, record right from your phone's browser, and send the finished studio-quality audio straight to your computer.

---

## How to Use It in 2 Minutes

1. **Choose Your Devices (Top Right)**
   - First dropdown: your **Microphone** (input).
   - Second dropdown: your **Headphones / Speakers** (output).
2. **Test & Tune Your Voice**
   - Click **Test Mic**, speak normally for 5 seconds, then click **Stop & Listen**.
   - Try voice styles like **Clean Studio**, **Deep Voice**, **Podcast Warm**, or **Broadcast**.
   - Open **Tune** if you want extra warmth, less room mud, or **Smooth Voice** for a smoother pitch.
   - Click **Use profile** to save it for recording.
3. **Record Your Voiceover**
   - Choose **Single** (one quick audio file) or **Project** (a multi-part script or video).
   - Click **Record** (or press `Space`).
   - Made a mistake? Pause half a second, press `R` (**Retake**), pause half a second, and say the line again.
4. **Find Your Saved Files**
   - Click **Open workspace ↗** in the left sidebar (saved in `Documents/DeepVoiceStudio`).

### Quick Shortcuts
- `Space` — Start or Stop recording
- `R` — Mark a mistake while recording so you can redo the line
- `B` — Switch between **Raw Mic** and **Studio Voice** to hear the difference

---

## Optional Extras (Pick Only What You Need)

| Want to do this? | What to install | Command (Mac) |
|---|---|---|
| **Use DeepVoice as your mic in Zoom, Discord, or OBS** | BlackHole (free virtual audio cable) | `brew install blackhole-2ch` *(Linux uses PipeWire automatically)* |
| **Record from your phone via QR code** | Cloudflare Tunnel (`cloudflared`) | `brew install cloudflared` |
| **Auto-trim pauses & match 130/150 WPM pace** | Local Whisper + FFmpeg | `brew install whisper-cpp ffmpeg` |

---

## Getting Started (Installing From Source)

> If you already have the **DeepVoice Studio** app installed in your **Applications** folder, just double-click it to open!  
> If you are setting it up from scratch on a new Mac or Linux PC, copy and paste these commands into **Terminal**:

### Step 1: Install the Build Tools (One-Time Setup)

**On macOS:**
1. Install Apple's command-line tools (click *Install* if a popup appears):
   ```sh
   xcode-select --install
   ```
2. Install Rust and the app packager:
   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   rustup update stable
   rustup target add wasm32-unknown-unknown
   cargo install tauri-cli --version "^3.0.0-alpha" --locked
   cargo install trunk --locked
   ```

**On Linux (Ubuntu / Debian):**
```sh
sudo apt update
sudo apt install -y libwebkit2gtk-4.1-dev libasound2-dev libssl-dev libgtk-3-dev pipewire-utils
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup update stable
rustup target add wasm32-unknown-unknown
cargo install tauri-cli --version "^3.0.0-alpha" --locked
cargo install trunk --locked
```

### Step 2: Download & Build DeepVoice Studio

```sh
git clone https://github.com/Gaurav-Wankhede/DeepVoice-Studio.git
cd DeepVoice-Studio
cargo tauri build
```

### Step 3: Install & Open the App

**On macOS:**
```sh
ditto "src-tauri/target/release/bundle/macos/DeepVoice Studio.app" "/Applications/DeepVoice Studio.app"
open "/Applications/DeepVoice Studio.app"
```

**On Linux:**  
Run the built binary or `.AppImage` inside `src-tauri/target/release/bundle/appimage/`.

---

<details>
<summary><strong>For Developers: Architecture, Output Folders & Tests</strong></summary>

### Signal Chain
- **Capture**: `cpal 0.18` -> lock-free `rtrb` ring buffer -> dedicated real-time OS DSP thread.
- **AI + Cleanup**: `rubato` 48 kHz FFT resampler -> `DeepFilterNet3` (`24 dB` `atten_lim`) + `RNNoise` VAD -> `0 ms` raw airflow onset guard + `30 ms` input lookahead -> `Earphone` + `Voice Focus`.
- **Tone & Dynamics**: `SmoothVoice` (YIN `F0` pitch stabilizer) -> `HysteresisGate` (manual mode) -> 8-band `wide::f32x8` SIMD Parametric EQ -> `SoftKneeCompressor` -> `SubWarmthExciter` -> `4 ms` `LookaheadLimiter` (`-1.0 dBFS`).
- **Outputs**: `0.35×` Live Monitor, `1.0×` System Virtual Mic, `24-bit` WAV + optional `_raw.wav` in `~/Documents/DeepVoiceStudio`, plus a Rust/Leptos WASM Mobile Companion PWA (`mobile-companion/`).

### Run Tests & Checks
```sh
cargo test --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets
node --test tests/dashboard.cjs
```

</details>
