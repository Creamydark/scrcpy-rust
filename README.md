# scrcpy-rust

**High-performance, memory-safe Android screen mirroring and control — written in Rust.**

[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)
[![Protocol](https://img.shields.io/badge/scrcpy_protocol-v5.0.1-success.svg)](https://github.com/Genymobile/scrcpy)
[![Rust](https://img.shields.io/badge/edition-2021-orange.svg)](Cargo.toml)

---

## Overview & Project Goal

`scrcpy` by Genymobile set the gold standard for lightweight, low-latency Android screen mirroring in C. **`scrcpy-rust`** reimagines the desktop client in idiomatic, modular **Rust** with three core goals:

1. **Memory Safety & Modularity:** Decompose the monolithic C client into clean, reusable Rust crates (`scrcpy-protocol`, `scrcpy-adb`, `scrcpy-media`, `scrcpy-ui`) so developers can embed Android streaming, control automation, or headless pipelines directly into Rust applications.
2. **Zero-Friction Desktop Experience:** Pair `scrcpy`'s speed with a refined desktop interface (`scrcpy-gui`) featuring **Light & Dark modes**, one-click **USB Cable** and **Wi-Fi Network** connection workflows, and automatic wireless pairing — no command-line flags required for everyday use.
3. **Low-Latency Native Pipeline:** Deliver crisp 60+ fps mirroring and synchronized desktop audio using a custom **OpenGL 3.3 YUV420P → RGB fragment shader**, `TCP_NODELAY` socket transport, latest-frame presentation, and bounded pure-Rust **CPAL** audio output.

> **Disclaimer:** `scrcpy-rust` is an independent, community-driven Rust implementation of the `scrcpy` desktop client. It is not affiliated with, endorsed by, or maintained by Genymobile.

---

## Key Features

- **Modern Desktop Launcher (`scrcpy-gui`):** Clean grouped layout with seamless **Light** and **Dark** themes, live device discovery, segmented quality controls (`Native` / `1080p` / `720p`, `16` / `8` / `4 Mbps`), and animated pill toggles.
- **One-Click USB & Wireless Mirroring:** Switch a USB-connected phone to wireless ADB (`tcpip 5555`) and connect over Wi-Fi in a single click, or connect directly by `IP:Port`.
- **GPU YUV420P Shader Rendering:** Uploads planar `Y`, `U`, and `V` textures directly to OpenGL (`glow`) for hardware-filtered color conversion without CPU RGBA bottlenecks.
- **Dynamic Aspect-Ratio & Orientation Fitting:** Automatically sizes and snaps the mirror window to the phone's exact portrait or landscape dimensions with zero letterbox/pillarbox bars.
- **Low-Latency Audio Forwarding:** Streams uncompressed 48 kHz stereo PCM via pure-Rust `cpal` with a tight ~20–40 ms ring buffer, automatically muting phone speakers while connected (with an option to keep phone speaker playback).
- **Interactive Touch Control:** Translates desktop mouse clicks and drags into scaled Android touch events over the `scrcpy` control channel.
- **Separate Headless CLI (`scrcpy-cli`):** Lightweight command-line binary built without GUI dependencies for headless testing, automation, and diagnostics.

---

## Architecture

The repository is organized as a Cargo workspace separating pure-Rust protocol and transport libraries from media and UI frontends:

| Crate | Type | Responsibility |
| :--- | :--- | :--- |
| [`crates/scrcpy-protocol`](crates/scrcpy-protocol) | Library | Pure-Rust v5.0.1 wire protocol: codec tags, 12-byte session/media packet headers, all 23 `ControlMsg` serializers, and streaming `DeviceMsg` deserializers. |
| [`crates/scrcpy-adb`](crates/scrcpy-adb) | Library | `adb` device discovery (USB & Wi-Fi), `tcpip` wireless pairing, reverse/forward tunnel management, `scrcpy-server` lifecycle, and handshake. |
| [`crates/scrcpy-media`](crates/scrcpy-media) | Library | `StreamDemuxer`, `VideoDecoder` / `AudioDecoder` traits, and `OpenH264Decoder` integration. |
| [`crates/scrcpy-ui`](crates/scrcpy-ui) | Library | Window configuration, UI event types, and desktop-to-device coordinate scaling. |
| [`crates/scrcpy-gui`](crates/scrcpy-gui) | Binary | Desktop GUI application (`eframe`/`egui`, custom OpenGL YUV420P renderer, `cpal` audio player). |
| [`crates/scrcpy-cli`](crates/scrcpy-cli) | Binary | Headless CLI client for command-line streaming and protocol inspection. |

---

## Getting Started

### Prerequisites

1. **Rust Toolchain** (`1.75+` recommended) — install via [rustup.rs](https://rustup.rs/).
2. **ADB (`adb`)** — install [Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools) and ensure `adb` is on your `PATH`.
3. **`scrcpy-server` (`v5.0.1`)** — download [`scrcpy-server-v5.0.1`](https://github.com/Genymobile/scrcpy/releases/tag/v5.0.1) from the official `Genymobile/scrcpy` release page, rename it to **`scrcpy-server`**, and place it in the project root (or alongside the compiled executable).
4. **Android Device** — enable **Developer Options → USB Debugging** on your Android phone.

### Build & Run

```powershell
# Clone the repository
git clone https://github.com/Creamydark/scrcpy-rust.git
cd scrcpy-rust

# Run the workspace test suite
cargo test --workspace

# Build and launch the desktop GUI (Release mode recommended)
cargo build -p scrcpy-gui --release
.\target\release\scrcpy-gui.exe
```

To build only the headless CLI without any UI crates:

```powershell
cargo build -p scrcpy-cli --release
.\target\release\scrcpy-cli.exe --help
```

### Controls During Mirroring (`scrcpy-gui`)
- **Left Click / Drag:** Tap and swipe on the Android screen.
- **`Esc`:** Disconnect the active mirroring session and return to the launcher.

---

## Roadmap

- [x] `scrcpy` v5.0.1 wire protocol (`ControlMsg`, `DeviceMsg`, session & media headers)
- [x] USB & Wireless (`adb tcpip`) device discovery and tunnel management
- [x] Modern Light/Dark desktop launcher (`scrcpy-gui`) and headless CLI (`scrcpy-cli`)
- [x] OpenGL 3.3 YUV420P fragment shader renderer with aspect-ratio window snapping
- [x] Low-latency pure-Rust `cpal` audio playback
- [x] Keyboard text/keycode injection, scroll wheel, and bi-directional clipboard sync
- [ ] Hardware-accelerated video decoding (Media Foundation / D3D11VA / VideoToolbox / VAAPI) & H.265 / AV1 support
- [x] Pure-Rust AAC compressed audio decoding for low-bandwidth Wi-Fi networks (`symphonia`)
- [x] Zero-transcode MP4 / MKV stream recording
- [x] Pure-Rust native ADB TCP client (`127.0.0.1:5037`, eliminating per-command `adb` subprocesses)

---

## Acknowledgments & License

This project builds upon the protocol design and Android server of **[Genymobile/scrcpy](https://github.com/Genymobile/scrcpy)** created by **Genymobile** ([Romain Vimont / `@rom1v`](https://github.com/rom1v) and contributors). At runtime, `scrcpy-rust` pushes and communicates with the upstream `scrcpy-server` binary.

Licensed under the **Apache License, Version 2.0**. See [LICENSE](LICENSE) and [NOTICE](NOTICE) for full license text and attribution details.
