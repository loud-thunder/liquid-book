# 🌊 Liquid Book

<p align="center">
  <strong>Turn static comic panels and storyboards into living, fluid motion comics.</strong>
</p>

<p align="center">
  <a href="https://github.com/loud-thunder/liquid-book/releases"><img src="https://img.shields.io/github/v/release/loud-thunder/liquid-book?color=blue&style=flat-square" alt="GitHub Release"></a>
  <img src="https://img.shields.io/badge/Rust-2021%20Edition-DEA584?style=flat-square&logo=rust" alt="Rust Edition">
  <img src="https://img.shields.io/badge/Platform-macOS%20(Apple%20Silicon)-black?style=flat-square&logo=apple" alt="macOS Apple Silicon">
  <img src="https://img.shields.io/badge/UI-egui%20%2F%20eframe-FF6F61?style=flat-square" alt="egui GUI">
  <a href="#license"><img src="https://img.shields.io/badge/License-MIT-brightgreen?style=flat-square" alt="License"></a>
</p>

---

## 📖 Overview

**Liquid Book** is a high-performance desktop studio that breathes cinematic motion into static illustrations, manga, webtoons, and animation storyboards. 

Instead of traditional, blurry cross-dissolves or manual keyframe rigging, Liquid Book uses **mass-conserving optimal transport dynamics** to naturally flow ink strokes between consecutive panels. Pen lines split, merge, and redraw themselves along customizable wavefronts—emulating how an artist's brush dances across the canvas in real time.

![Liquid Book](docs/screenshot.png)

---

## ✨ Key Features

- 🖋️ **Natural Ink Flow Transitions**: Pen strokes split and merge dynamically across frames without ghostly cross-fades or motion blur artifacts.
- 🌊 **Staggered Drawing Wavefronts**: Direct the flow of drawing strokes across the screen using customizable propagation patterns (Left-to-Right, Radial, Spiral, and more).
- ⚡ **Interactive Storyboard & Timeline**: Add, reorder, preview, and fine-tune frame holds and transition timings with immediate visual feedback.
- 🧪 **Liquid vs. Particle Render Modes**: Choose between fluid droplet coalescence (*Liquid Ink*) or distinct stippled pen dust (*Crisp Particles*).
- 🎬 **Production-Ready Export**: Render high-framerate animations directly to GIF, MP4 (via FFmpeg integration), or numbered PNG sequences powered by multi-threaded Rayon execution.
- 🪶 **Blazing-Fast Native GUI**: Lightweight, instant-startup desktop application built on Rust and `egui`.

---

## 🚀 4-Step Creator Workflow

```
1. Import Panels  ──▶  2. Tune Physics  ──▶  3. Choose Wavefront  ──▶  4. Preview & Export
```

### 1. Import & Sequence Storyboard Panels
Drag and drop your storyboard artwork or comic panels into Liquid Book. Reorder panels along the interactive timeline, adjust hold durations per frame, and configure seamless loop-backs for cyclical animations.

### 2. Tune Ink Physics & Viscosity
Dial in the look of your medium:
- **Liquid Radius**: Controls how ink droplets attract and pool together.
- **Ink Contrast**: Sets stroke crispness and edge sharpness.
- **Arc Curvature**: Injects organic parabolic arcs into particle trajectories.
- **White Cutoff**: Automatically isolates pen ink from paper backgrounds.

### 3. Direct the Drawing Wavefront
Guide how the next panel reveals itself. Set directional waves and sequential stroke bursting so individual inked lines draw on in expressive choreographies:

| Wavefront Mode | Visual Dynamic | Ideal Scene Application |
| :--- | :--- | :--- |
| **Left to Right** | Linear sweep from left to right | Reading direction, panel reveals, panning action |
| **Right to Left** | Linear sweep from right to left | Manga reading order, reverse reveals |
| **Top to Bottom** | Vertical downward cascade | Rain, falling sequences, gravity-driven reveals |
| **Bottom to Top** | Vertical upward rush | Explosions, ascensions, upward perspective shifts |
| **Radial Outward** | Expanding circular ripples from center | Shockwaves, emotional impact beats, sudden realizations |
| **Diagonal** | Dynamic 45-degree corner sweep | Dynamic action manga, sword strikes, speedlines |
| **Uniform** | All ink particles transition simultaneously | Ambient ambient shifts, full-canvas dissolves |

### 4. Real-Time Scrub & Multi-Threaded Export
Scrub back and forth along the timeline with instant visual feedback. When satisfied, export your sequence in your format of choice:

- **Animated GIF**: Optimized palette quantization for web and social media.
- **MP4 Video**: High-bitrate video export ready for editing suites and reels.
- **PNG Sequence**: Uncompressed numbered frames for compositing in DaVinci Resolve, Premiere, or After Effects.

---

## 🎨 Creative Reference Guide

### Transition Render Modes

| Mode | Visual Character | Best Used For |
| :--- | :--- | :--- |
| **Liquid Ink** | Continuous ink density with organic droplet blending | Watercolor, wet brush inking, atmospheric dissolves |
| **Liquid Simulation** | PIC/FLIP hybrid fluid solver with swirling, temporally coherent ink motion | Cinematic ink flow, viscous paint transitions, organic redraws |
| **Crisp Particles** | Sharp, granular stippling and dot dispersion | Manga screen tones, pencil sketches, particulate disintegrations |

### Easing Dynamics

| Curve | Motion Feel |
| :--- | :--- |
| **Smoothstep** | Natural acceleration and soft deceleration (default) |
| **Cubic In-Out** | Dramatic theatrical pauses with rapid midpoint transit |
| **Sine In-Out** | Subtle, hypnotic pacing for gentle sequences |
| **Linear** | Mechanical, uniform motion across time |

---

## 📦 Installation (macOS - Apple Silicon)

Stand-alone precompiled binaries are provided for macOS on Apple Silicon (M1/M2/M3/M4).

### Option 1: Quick Install (Recommended)

Run this one-liner in your terminal to fetch the latest `liquid-book` binary to `~/.local/bin`:

```bash
mkdir -p ~/.local/bin && \
curl -fsSL https://github.com/loud-thunder/liquid-book/releases/download/v1.2.0/liquid-book -o ~/.local/bin/liquid-book && \
chmod +x ~/.local/bin/liquid-book
```

> [!TIP]
> Make sure `~/.local/bin` is in your `PATH`. If not, add `export PATH="$HOME/.local/bin:$PATH"` to your `~/.zshrc`.

### Option 2: Manual Download

1. Go to the [Releases](https://github.com/loud-thunder/liquid-book/releases/tag/v1.2.0) page.
2. Under **Assets**, download `liquid-book`.
3. Move the binary into your PATH:
   ```bash
   mkdir -p ~/.local/bin
   mv ~/Downloads/liquid-book ~/.local/bin/liquid-book
   chmod +x ~/.local/bin/liquid-book
   ```

### macOS Gatekeeper Notice
The release binary is not notarized, so on first launch macOS may block it (`killed` / `SIGKILL`). Run the following depending on your macOS version:

**macOS 15+ (Sequoia and newer)** — the blocking attribute is `com.apple.provenance` (`com.apple.quarantine` is usually absent, so removing quarantine alone will fail):

```bash
xattr -d com.apple.provenance ~/.local/bin/liquid-book
# If the app is still killed, ad-hoc re-sign — this is often the step that fixes it:
codesign -s - --force ~/.local/bin/liquid-book
```

**Pre-Sequoia macOS** — remove the quarantine flag:

```bash
xattr -d com.apple.quarantine ~/.local/bin/liquid-book
```

Diagnose with `xattr -l ~/.local/bin/liquid-book` if unsure which attribute is set.

---

## 🖥️ Launching the Application

Once installed, simply run:

```bash
liquid-book
```

Or open a specific project directly:

```bash
liquid-book /path/to/project.json
```

---

## 🛠️ Building from Source

To compile Liquid Book locally:

```bash
# 1. Clone the repository
git clone https://github.com/loud-thunder/liquid-book.git
cd liquid-book

# 2. Run test suite
cargo test

# 3. Build optimized release binary
cargo build --release

# The compiled binary will be ready at:
./target/release/liquid-book
```

Or install directly from crates.io:

```bash
cargo install liquid-book
```

---

## 📄 License

This project is licensed under the [MIT License](LICENSE).
