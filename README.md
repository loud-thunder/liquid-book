# Liquid Book

> Movie comic book builder with optimal-transport ink morphing transitions.

Liquid Book turns static comic panels and storyboards into cinematic, living motion comics. It calculates mass-conserving optimal transport couplings between consecutive comic frames to generate fluid ink-morphing transitions with customizable drawing wavefronts, easing curves, and sequential stroke bursts.

---

## Features

- **Optimal-Transport Ink Morphing**: Fluidly morphs pen strokes and ink density across frames using multi-scale mass transport.
- **Staggered Wavefronts & Burst Dynamics**: Directional drawing waves (Left-to-Right, Top-to-Bottom, Radial Outward, Spiral) with customizable stroke bursting.
- **Interactive Storyboard & Timeline**: Add, reorder, preview, and adjust frame hold durations and transition timings in real time.
- **Render Modes**: Switch between Ink Morphing, Crossfade, and Hard Cut transitions.
- **Animation Export**: Export high-resolution animations to animated GIF or numbered PNG image sequences with multi-threaded rendering.
- **Standalone GUI**: Lightweight native desktop GUI powered by `eframe` / `egui`.

---

## Installation (macOS - Apple Silicon)

Release binaries are distributed as standalone executables attached to GitHub Releases.

### Option 1: Quick Install (Recommended)

Run this one-liner in your terminal to download the latest `liquid-book` binary directly into `~/.local/bin` and make it executable:

```bash
mkdir -p ~/.local/bin && \
curl -fsSL https://github.com/loud-thunder/liquid-book/releases/download/v1.0.0/liquid-book -o ~/.local/bin/liquid-book && \
chmod +x ~/.local/bin/liquid-book
```

### Option 2: Manual Download

1. Navigate to the [Releases](https://github.com/loud-thunder/liquid-book/releases/tag/v1.0.0) page on GitHub.
2. Under **Assets**, download the `liquid-book` executable.
3. Move the downloaded binary to your local bin directory:
   ```bash
   mkdir -p ~/.local/bin
   mv ~/Downloads/liquid-book ~/.local/bin/liquid-book
   chmod +x ~/.local/bin/liquid-book
   ```

### Ensure `~/.local/bin` is in your `PATH`

If `~/.local/bin` is not already in your shell's `PATH`, add it to your `~/.zshrc` (default shell on macOS):

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
source ~/.zshrc
```

### macOS Gatekeeper Notice

Because the binary is distributed directly from GitHub without an Apple Developer notarization certificate, macOS Gatekeeper may show a warning when launched for the first time. To remove the quarantine attribute:

```bash
xattr -d com.apple.quarantine ~/.local/bin/liquid-book
```

---

## Running the GUI

Once installed in `~/.local/bin`, you can launch the application from any terminal directory:

```bash
liquid-book
```

---

## Building from Source

To compile `liquid-book` from source, ensure you have Rust (1.80+) installed:

```bash
# Clone the repository
git clone https://github.com/loud-thunder/liquid-book.git
cd liquid-book

# Run tests
cargo test

# Build optimized release binary
cargo build --release

# The compiled binary will be at:
./target/release/liquid-book
```

To install your locally compiled build directly to `~/.local/bin`:

```bash
mkdir -p ~/.local/bin
cp target/release/liquid-book ~/.local/bin/liquid-book
```

---

## License

MIT / Apache-2.0
