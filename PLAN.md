# `bgEasyLax` — Wayland Background Image Daemon (v1 Implementation Plan)

---

## 1. Title & Project Goal

### 1.1 Project Scope for v1
The goal of **`bgEasyLax` v1** is to build a minimal, rock-solid, multi-monitor Wayland wallpaper daemon written in Rust. It reads a static image (PNG, JPEG, WebP) from disk, adapts it according to user-selected scaling modes (`fill`, `fit`, `stretch`, `center`, `tile`), formats the raw pixels into Wayland-native shared memory (`wl_shm`), and displays the wallpaper on all attached monitors using the `zwlr_layer_shell_v1` protocol.

The daemon is designed to:
- Be **lightweight & resource-efficient**: Paint the wallpaper once per output, keep memory usage low, and idle at 0% CPU via a Unix event loop until an output event (hotplug, mode change, scale change) or shutdown signal occurs.
- Support **HiDPI integer scaling** cleanly without blurry compositor interpolation.
- Support **multi-monitor setups** dynamically, listening for runtime monitor plug/unplug events.
- Be built on standard, well-maintained crates in the modern Wayland ecosystem:
  - **`smithay-client-toolkit` (`0.21.1`)** & **`wayland-client` (`0.31`)** for idiomatic Wayland protocol abstractions.
  - **`calloop` (`0.14`)** with Unix signal integration (`SIGINT`, `SIGTERM`) for zero-CPU event loop multiplexing.
  - **`image` (`0.25`)** for fast, safe decoding of common image formats.
  - **`fast_image_resize` (`5`)** for hardware-accelerated (SIMD) image scaling.
  - **`clap` (`4.5`)** with derive macros for an ergonomic command-line interface.

### 1.2 Current Repository State
The repository was previously bootstrapped with dependencies for a GPUI and OpenCV face-tracking parallax prototype:
- **`Cargo.toml`**: Contains `gpui`, `gpui_platform`, and `opencv`.
- **`src/main.rs`**: A hello-world test application built on GPUI window management.
- **`flake.nix`**: A Nix flake providing development shells with Clang, OpenCV, Vulkan, and X11/Wayland C-libraries.
- **`test-image.png`**: An image located in the repository root, ready to be used as our test fixture for wallpaper rendering.

*Note for v1 milestone*: The parallax / OpenCV face-tracking features are intentionally deferred to future iterations. For v1, we focus on establishing a rock-solid Wayland `wlr-layer-shell` daemon foundation.

### 1.3 Compositor Compatibility
Wayland does not have a single monolithic desktop API. Surface placement is governed by extension protocols. `bgEasyLax` targets **`zwlr_layer_shell_v1`**, which is the de-facto standard across the Wayland ecosystem:

| Compositor / Desktop | Supported? | Notes |
| :--- | :--- | :--- |
| **Sway / River / Wayfire / Labwc** | **Yes** | Native `wlroots` compositors; reference implementations for `wlr-layer-shell`. |
| **Hyprland** | **Yes** | Fully implements `zwlr_layer_shell_v1`. |
| **Niri** | **Yes** | Fully implements `zwlr_layer_shell_v1`. |
| **COSMIC (System76)** | **Yes** | Implements `wlr-layer-shell` alongside custom desktop protocols. |
| **KDE Plasma 6** | **Yes** | Implements `zwlr_layer_shell_v1` (with minor input region quirks detailed below). |
| **GNOME / Mutter** | **No** | GNOME upstream explicitly refuses to implement `wlr-layer-shell`. GNOME wallpapers must be set via `GSettings` / GNOME Shell extensions. |

---

## 2. How Wayland Background Processes Work (Architecture & Protocol Deep-Dive)

### 2.1 The Wayland Architecture Model

In Wayland, clients cannot arbitrate their own absolute screen coordinates (`x, y`). Standard desktop applications create top-level windows (`xdg_toplevel`), leaving window placement, tiling, or floating up to the compositor.

For system UI components—such as wallpapers, status bars, notification popups, and lockscreens—the compositor exposes the **`zwlr_layer_shell_v1`** protocol. This interface allows a client to request that its surface be anchored to a specific output on a specific **layer** of the display stack.

```
+----------------------------------------------------------------------------------+
|                               WAYLAND COMPOSITOR                                 |
|                       (Sway, Hyprland, River, Plasma 6)                          |
+----------------------------------------------------------------------------------+
    ^                    ^                      ^                        ^
    | wl_registry        | zwlr_layer_shell_v1  | wl_shm                 | wl_output
    | (Global discovery) | (Surface placement)  | (Shared buffer memory) | (Geometry)
    v                    v                      v                        v
+----------------------------------------------------------------------------------+
|                                bgEasyLax DAEMON                                  |
|                                                                                  |
|  +--------------------+   +-----------------------+   +-----------------------+  |
|  |     calloop        |   |   fast_image_resize   |   |   SCTK SlotPool       |  |
|  |   Event Loop       |-->|   Aspect Resize/Crop  |-->|   Xrgb8888 Pixel SHM  |  |
|  | (Wayland + Signals)|   |   (SIMD Multi-mode)   |   |   Zero-copy Buffers   |  |
|  +--------------------+   +-----------------------+   +-----------------------+  |
+----------------------------------------------------------------------------------+
```

### 2.2 Core Wayland Objects & Their Roles

1. **`wl_display`**: The core Wayland connection handle representing the Unix domain socket connection (`$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY`).
2. **`wl_registry`**: The global catalog registry. The compositor emits events introducing available global singletons (`wl_compositor`, `wl_shm`, `wl_output`, `zwlr_layer_shell_v1`).
3. **`wl_compositor`**: The factory object used to create basic `wl_surface` and `wl_region` objects.
4. **`wl_output`**: Represents a physical or virtual monitor. It broadcasts name (`DP-1`, `HDMI-A-1`), physical size, current mode (resolution, refresh rate), and integer scale factor.
5. **`zwlr_layer_shell_v1`**: The global factory used to convert a plain `wl_surface` into a `zwlr_layer_surface_v1`.
6. **`wl_shm` & `wl_shm_pool`**: The shared-memory allocator protocol used to pass pixel buffers between client and compositor.

---

### 2.3 Layer Shell Configuration for Wallpapers

When `bgEasyLax` creates a layer surface for an output, it must configure several critical properties before presenting pixels:

#### 1. `Layer::Background`
The layer shell organizes surfaces into 4 distinct z-index tiers:
- `Overlay`: Screen locks, fullscreen overlays, critical warnings.
- `Top`: Status bars, system docks, notification toasts.
- `Bottom`: Desktop widgets, desktop icons.
- **`Background`**: The lowest possible tier. Everything in `Bottom`, `Top`, and `Overlay` renders above it.

#### 2. `Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT`
Anchoring to all four edges tells the compositor: *"Stretch this surface across the entire monitor output boundary."*

#### 3. `set_exclusive_zone(-1)`
- **Positive values (`> 0`)**: Used by panels/bars (e.g., Waybar) to declare: *"Reserve 32 pixels along this edge; do not allow normal windows to cover me."*
- **`0`**: Does not reserve space, but can still participate in layer avoidance calculations depending on the compositor.
- **`-1`**: Explicitly declares: *"I ignore all exclusive zones."* The wallpaper will span behind panels, status bars, and docks, rather than being shrunk or displaced when a bar is present.

#### 4. `set_keyboard_interactivity(KeyboardInteractivity::None)`
Wallpapers must never steal keyboard focus from the user's active windows or application launcher.

#### 5. `set_size(0, 0)`
Setting width = 0 and height = 0 indicates that the client does not dictate surface dimensions. Because all four anchors are set, the compositor will compute the dimensions and send them back in a `configure` event.

#### 6. Input Region Handling (`wl_surface.set_input_region`)
A wallpaper sits underneath everything, but if it accepts mouse clicks, desktop clicks (such as right-clicking to open a desktop menu or clicking to select desktop icons) might be swallowed.
- **wlroots / Sway / River / Labwc**: Creating an empty region (`Region::new(&compositor_state)` without adding any rectangles) and calling `wl_surface.set_input_region(Some(empty_region.wl_region()))` makes the surface completely transparent to mouse and touch input. All clicks fall cleanly through to whatever is behind it or to compositor bindings.
- **KDE Plasma 6 Quirk**: Under KDE Plasma's Wayland session, setting an empty input region causes clicks to fall through to Plasma's own background desktop process (`org_kde_plasma_shell`), which may pop up Plasma's wallpaper or folder context menu. For maximum compatibility on wlroots/Hyprland/Niri, an empty input region is standard.

---

### 2.4 The "Commit-Before-Configure" Handshake

One of the most frequent points of confusion for Wayland beginners is the initial surface setup handshake. **You cannot simply create a surface, attach a buffer, and show it.** The compositor must first determine how large the surface should be.

Here is the exact protocol lifecycle:

```
bgEasyLax (Client)                                Compositor
        |                                              |
        |--- 1. wl_compositor.create_surface() ------->|  (Create raw wl_surface)
        |--- 2. zwlr_layer_shell.get_layer_surface() ->|  (Wrap into LayerSurface)
        |--- 3. set_layer(Background) ---------------->|
        |--- 4. set_anchor(TOP|BOTTOM|LEFT|RIGHT) ---->|
        |--- 5. set_exclusive_zone(-1) --------------->|
        |--- 6. set_size(0, 0) ----------------------->|
        |--- 7. set_input_region(empty_region) ------->|
        |--- 8. wl_surface.commit() ------------------>|  [INITIAL EMPTY COMMIT]
        |                                              |  Compositor receives state,
        |                                              |  computes screen geometry.
        |<-- 9. zwlr_layer_surface.configure(w, h, s) -|  Compositor responds with sizes
        |                                              |  and serial number 's'.
        |--- 10. ack_configure(s) -------------------->|  (Handled automatically by SCTK)
        |                                              |
        | [Client allocates buffer: (w * scale, h * scale)]
        | [Client renders & converts image pixels to Xrgb8888]
        |                                              |
        |--- 11. wl_surface.attach(buffer) ----------->|
        |--- 12. wl_surface.damage_buffer(0, 0, W, H)->|
        |--- 13. wl_surface.commit() ----------------->|  [FRAME COMMIT]
        |                                              |  Compositor displays wallpaper!
```

**Key Rule**: If step 8 (the initial empty commit) is omitted, the compositor will never send step 9 (`configure`), and the daemon will hang indefinitely waiting for output dimensions.

---

### 2.5 Shared Memory (`wl_shm`) & SCTK's `SlotPool`

Unlike X11 (where clients send rendering commands over a socket), Wayland clients render into memory buffers on their own and share them with the compositor.

1. **Operating System Level**:
   - The client creates an anonymous shared-memory file descriptor using the Linux system call `memfd_create`.
   - The file is resized with `ftruncate` to hold the uncompressed pixel data:
     $$\text{size} = \text{width} \times \text{height} \times 4\text{ bytes}$$
   - The client maps this file descriptor into its own address space using `mmap`.
2. **Wayland Protocol Level**:
   - The file descriptor is passed to the compositor over the Unix domain socket using `SCM_RIGHTS` ancillary control messages.
   - The client issues `wl_shm.create_pool(fd, size)` to produce a `wl_shm_pool`.
   - From this pool, `wl_shm_pool.create_buffer(offset, width, height, stride, format)` creates individual `wl_buffer` handles.
3. **Buffer Ownership & Synchronization**:
   - When `wl_surface.attach(buffer)` and `wl_surface.commit()` are invoked, ownership of that buffer's memory is lent to the compositor.
   - The client **must not write to that buffer** while the compositor is reading it. Once the compositor finishes compositing the frame, it sends a `wl_buffer.release` event back to the client.
4. **Why `SlotPool` from SCTK?**
   Managing raw file descriptors, resizing when monitors change resolution, and tracking per-buffer `release` events manually requires hundreds of lines of error-prone unsafe C-FFI. SCTK provides **`SlotPool`**, which handles memory mapping, slot allocation, dynamic pool expansion, and release tracking safely.

---

### 2.6 The Pixel Format & Endianness Gotcha (`Xrgb8888`)

Wayland's default format for opaque windows and desktop surfaces is `wl_shm::Format::Xrgb8888` (or `Argb8888` for transparent surfaces).

#### The Trap
`Xrgb8888` is defined by the Wayland specification as a **32-bit unsigned integer in host endianness**:
$$\text{uint32\_t} = 0\text{x}XXRRGGBB$$

On little-endian architectures (which include virtually all modern x86_64 and AArch64 systems):
- Byte 0 (lowest address) = **Blue** (`0xBB`)
- Byte 1 = **Green** (`0xGG`)
- Byte 2 = **Red** (`0xRR`)
- Byte 3 (highest address) = **Unused / Alpha** (`0xXX`)

In contrast, Rust's `image` crate decodes images into standard RGBA byte sequences:
- Byte 0 = **Red**
- Byte 1 = **Green**
- Byte 2 = **Blue**
- Byte 3 = **Alpha**

If you directly copy `RgbaImage` bytes into an `Xrgb8888` buffer without converting, **the red and blue channels will be swapped**. Skin tones will appear bright blue, and blue skies will appear orange/red!

#### The Fix (Byte Swizzle)
```rust
// Source RGBA pixel -> Destination Host-Endian XRGB8888 (BGRA in memory)
dst_slice[0] = b;      // Blue
dst_slice[1] = g;      // Green
dst_slice[2] = r;      // Red
dst_slice[3] = 0xFF;   // Unused / Opaque Alpha
```

---

### 2.7 HiDPI Integer Scaling

When a user runs a 4K display at a scale factor of 2:
1. The compositor sends a `configure` event with **logical coordinates** (e.g., $1920 \times 1080$).
2. The `OutputInfo` provides a `scale_factor` of `2`.
3. If the client allocates a $1920 \times 1080$ buffer, the compositor will upscale it using bilinear or nearest-neighbor filtering, resulting in a blurry wallpaper.
4. **The correct approach**:
   - Physical render dimensions:
     $$\text{render\_width} = \text{logical\_width} \times \text{scale\_factor}$$
     $$\text{render\_height} = \text{logical\_height} \times \text{scale\_factor}$$
   - Allocate the `SlotPool` buffer at the physical resolution ($3840 \times 2160$).
   - Notify the compositor of the buffer's pixel density:
     ```rust
     surface.set_buffer_scale(scale_factor);
     ```
   - Notify damage using buffer coordinates:
     ```rust
     surface.damage_buffer(0, 0, render_width as i32, render_height as i32);
     ```
   This guarantees that every physical monitor pixel receives a 1:1 mapped source pixel.

---

### 2.8 Why `calloop` Instead of `blocking_dispatch`?

A naive Wayland client runs in a tight loop:
```rust
loop {
    event_queue.blocking_dispatch(&mut app_state).unwrap();
}
```
**Why this is insufficient for a production daemon:**
1. **Signal Handling**: When systemd or a user sends `SIGTERM` or presses `Ctrl+C` (`SIGINT`), `blocking_dispatch` blocks inside `poll()` or `epoll_wait()` on the Wayland socket. The process either aborts abruptly without running Rust destructors, or fails to terminate until the next mouse movement triggers a Wayland event.
2. **Future Extensibility**: A wallpaper daemon often needs timers (e.g., cycling wallpapers every 15 minutes) or a Unix domain socket for IPC (e.g., a CLI command `bgeazylax set next.jpg`).
3. **The Solution**: **`calloop`** is an event loop multiplexer. By attaching `WaylandSource` (which monitors the Wayland connection fd) and `Signals` (which monitors Linux `signalfd`) to the same `calloop::EventLoop`, the daemon wakes up instantaneously for Wayland messages OR Unix signals, while staying at **0% CPU** when idle.

---

## 3. Target Module Structure

To keep the codebase maintainable, modular, and easy to test, the application is divided into four focused modules:

```
src/
├── main.rs     # Daemon lifecycle, calloop event loop, signal handling, initialization
├── cli.rs      # Clap argument parser, scaling mode enums, color parsing
├── render.rs   # Image loading, SIMD scaling algorithms, color fills, pixel swizzling
└── wayland.rs  # SCTK state machine, output tracking, layer surface handlers, dispatch macros
```

### Module Responsibilities Breakdown

```
+---------------------------------------------------------------------------------+
|                                   src/main.rs                                   |
|  - Initialize env_logger                                                        |
|  - Parse CLI arguments via cli::Args::parse()                                   |
|  - Load source image into memory once via render::LoadedImage::load()           |
|  - Connect to Wayland server (Connection::connect_to_env)                       |
|  - Bind globals (Compositor, LayerShell, Shm, OutputState)                      |
|  - Setup calloop EventLoop with WaylandSource and Unix Signals (SIGINT/SIGTERM) |
|  - Run event loop to clean termination                                          |
+---------------------------------------------------------------------------------+
                                       |
                 +---------------------+---------------------+
                 v                                           v
+---------------------------------+         +----------------------------------+
|           src/cli.rs            |         |          src/render.rs           |
|  - Clap CLI definition          |         |  - Decode PNG/JPEG/WebP to RGBA  |
|  - Scaling modes:               |         |  - Scale modes via               |
|    Fill, Fit, Stretch,          |         |    fast_image_resize 5:          |
|    Center, Tile                 |         |    * Fill: aspect cover + crop   |
|  - Hex color parsing (#RRGGBB)  |         |    * Fit: aspect contain + pad   |
|  - Output filter (--output)     |         |    * Stretch: direct non-aspect  |
+---------------------------------+         |    * Center: 1:1 centered + pad  |
                                            |    * Tile: repeat pattern        |
                                            |  - RGBA -> Xrgb8888 host-endian  |
                                            |    swizzle into SHM buffer       |
                                            +----------------------------------+
                                                             ^
                                                             |
                                            +----------------------------------+
                                            |          src/wayland.rs          |
                                            |  - AppState & OutputSurface      |
                                            |  - SCTK 0.21.1 delegate macros   |
                                            |  - OutputHandler (hotplug)       |
                                            |  - LayerShellHandler (configure) |
                                            |  - CompositorHandler (scaling)   |
                                            |  - SlotPool buffer allocation    |
                                            +----------------------------------+
```

---

## 4. Step-by-Step Implementation Plan

### Step 1: Update Dependencies (`Cargo.toml`)

Remove the outdated GPUI and OpenCV dependencies, replacing them with the lightweight Wayland stack.

#### Dependency Configuration (`Cargo.toml`)
```toml
[package]
name = "bgEasyLax"
version = "0.1.0"
edition = "2024"

[dependencies]
# Wayland client toolkit & core protocol bindings
smithay-client-toolkit = { version = "0.21.1", default-features = false, features = ["calloop"] }
wayland-client = "0.31"

# Event loop multiplexing & Unix signal handling
# NOTE: 'features = ["signals"]' is mandatory; it is disabled by default in calloop!
calloop = { version = "0.14", features = ["signals"] }

# Image decoding (formats enabled explicitly to minimize compile times)
image = { version = "0.25", default-features = false, features = ["png", "jpeg", "webp"] }

# High-performance SIMD image resizing
fast_image_resize = { version = "5", features = ["image"] }

# Command line parsing
clap = { version = "4.5", features = ["derive"] }

# Error handling & structured logging
anyhow = "1.0"
log = "0.4"
env_logger = "0.11"
```

#### Why These Specific Flags Matter:
1. `smithay-client-toolkit`: Setting `default-features = false` and enabling `features = ["calloop"]` pulls in the SCTK `reexports::calloop_wayland_source::WaylandSource` adapter without compiling unused rendering utilities.
2. `calloop`: `features = ["signals"]` is required to access `calloop::signals::Signals` via Linux `signalfd`.
3. `image`: Explicitly listing `["png", "jpeg", "webp"]` speeds up build times by omitting unused formats (TIFF, BMP, EXR, AVIF).
4. `flake.nix` cleanup: The existing `flake.nix` already provides `wayland` and `pkg-config`. If desired, `opencv` and `llvmPackages.clang` can be removed later to trim the Nix closure.

---

### Step 2: Implement CLI & Configuration (`src/cli.rs`)

`src/cli.rs` defines the options the user passes when invoking `bgEasyLax`.

#### Code Blueprint (`src/cli.rs`)
```rust
use clap::{Parser, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ScaleMode {
    /// Scale image to fill screen, cropping excess (aspect ratio preserved)
    Fill,
    /// Scale image to fit inside screen, letterboxing borders (aspect ratio preserved)
    Fit,
    /// Stretch image to match exact screen dimensions (aspect ratio ignored)
    Stretch,
    /// Place image centered 1:1 without scaling, padding remaining space
    Center,
    /// Repeat the image horizontally and vertically across the screen
    Tile,
}

#[derive(Parser, Debug, Clone)]
#[command(
    name = "bgEasyLax",
    author = "bgEasyLax Contributors",
    version,
    about = "A fast, lightweight Wayland background image daemon"
)]
pub struct Args {
    /// Path to the wallpaper image (PNG, JPEG, WebP)
    #[arg(short, long)]
    pub image: PathBuf,

    /// Wallpaper scaling mode
    #[arg(short, long, value_enum, default_value = "fill")]
    pub mode: ScaleMode,

    /// Background fill color for letterboxed or centered areas in hex (#RRGGBB)
    #[arg(short, long, default_value = "#000000", value_parser = parse_hex_color)]
    pub color: [u8; 3],

    /// Specific output/monitor to apply wallpaper to (e.g. DP-1). Defaults to all monitors.
    #[arg(short, long)]
    pub output: Option<String>,
}

/// Parses a hex color string like "#1a1b26" or "1a1b26" into an RGB byte array [r, g, b].
fn parse_hex_color(s: &str) -> Result<[u8; 3], String> {
    let clean = s.strip_prefix('#').unwrap_or(s);
    if clean.len() != 6 {
        return Err(format!("Hex color must be 6 hex characters (got '{}')", s));
    }
    let r = u8::from_str_radix(&clean[0..2], 16).map_err(|e| e.to_string())?;
    let g = u8::from_str_radix(&clean[2..4], 16).map_err(|e| e.to_string())?;
    let b = u8::from_str_radix(&clean[4..6], 16).map_err(|e| e.to_string())?;
    Ok([r, g, b])
}
```

#### Why Decoupling Matters:
By isolating configuration parsing from Wayland state, this structure can later be reused seamlessly if we add support for configuration files (`~/.config/bgeazylax/config.toml`) or dynamic updates via an IPC socket.

---

### Step 3: Implement Image Decoding, Scaling & BGRA Conversion (`src/render.rs`)

This module decodes the source image once and provides an efficient pipeline to scale, crop, and convert the pixels into the shared-memory canvas requested by each monitor.

#### Why `fast_image_resize` 5?
Standard `image::DynamicImage::resize` performs scalar floating-point convolutions on the CPU, which can take 150–300 ms on a 4K image. `fast_image_resize` utilizes SIMD instructions (AVX2, SSE4.1, NEON) to resize the same 4K image in 10–25 ms, eliminating display hitching during monitor hotplugging or resolution changes.

#### Code Blueprint (`src/render.rs`)
```rust
use anyhow::{Context, Result};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeOptions, Resizer};
use image::{ImageReader, RgbaImage};
use std::num::NonZeroU32;
use std::path::Path;

use crate::cli::ScaleMode;

pub struct LoadedImage {
    pub rgba: RgbaImage,
    pub width: u32,
    pub height: u32,
}

impl LoadedImage {
    /// Loads and decodes an image file into an RGBA8 buffer in memory.
    pub fn load(path: &Path) -> Result<Self> {
        let dynamic = ImageReader::open(path)
            .with_context(|| format!("Failed to open image file: {:?}", path))?
            .with_guessed_format()
            .context("Failed to determine image file format")?
            .decode()
            .context("Failed to decode image pixels")?;

        let rgba = dynamic.to_rgba8();
        let (width, height) = rgba.dimensions();

        Ok(Self { rgba, width, height })
    }

    /// Renders the loaded image onto a target canvas slice in host-endian Xrgb8888 format.
    pub fn render_to_canvas(
        &self,
        target_width: u32,
        target_height: u32,
        mode: ScaleMode,
        bg_color: [u8; 3],
        canvas: &mut [u8],
    ) -> Result<()> {
        let expected_len = (target_width * target_height * 4) as usize;
        assert_eq!(
            canvas.len(),
            expected_len,
            "Target canvas buffer size mismatch"
        );

        match mode {
            ScaleMode::Fill => self.render_fill(target_width, target_height, canvas)?,
            ScaleMode::Fit => self.render_fit(target_width, target_height, bg_color, canvas)?,
            ScaleMode::Stretch => self.render_stretch(target_width, target_height, canvas)?,
            ScaleMode::Center => self.render_center(target_width, target_height, bg_color, canvas),
            ScaleMode::Tile => self.render_tile(target_width, target_height, canvas),
        }

        Ok(())
    }

    /// FILL: Scales image preserving aspect ratio to cover entire screen, cropping excess edges.
    fn render_fill(&self, target_w: u32, target_h: u32, canvas: &mut [u8]) -> Result<()> {
        let src_aspect = self.width as f64 / self.height as f64;
        let dst_aspect = target_w as f64 / target_h as f64;

        // Calculate intermediate dimensions so the image completely covers (target_w, target_h)
        let (inter_w, inter_h) = if src_aspect > dst_aspect {
            // Source is wider than destination: match height, crop width
            let w = (target_h as f64 * src_aspect).round() as u32;
            (w.max(target_w), target_h)
        } else {
            // Source is taller than destination: match width, crop height
            let h = (target_w as f64 / src_aspect).round() as u32;
            (target_w, h.max(target_h))
        };

        let resized_rgba = self.resize_simd(inter_w, inter_h)?;

        // Center-crop into the final canvas
        let crop_x = (inter_w - target_w) / 2;
        let crop_y = (inter_h - target_h) / 2;

        for y in 0..target_h {
            let src_row_start = ((crop_y + y) * inter_w + crop_x) as usize * 4;
            let dst_row_start = (y * target_w) as usize * 4;

            for x in 0..target_w {
                let s = src_row_start + (x as usize * 4);
                let d = dst_row_start + (x as usize * 4);

                // Swizzle RGBA -> Host-endian XRGB8888 (BGRA in memory)
                canvas[d] = resized_rgba[s + 2];     // B
                canvas[d + 1] = resized_rgba[s + 1]; // G
                canvas[d + 2] = resized_rgba[s];     // R
                canvas[d + 3] = 0xFF;                // X
            }
        }
        Ok(())
    }

    /// FIT: Scales image preserving aspect ratio to fit inside screen, letterboxing borders.
    fn render_fit(
        &self,
        target_w: u32,
        target_h: u32,
        bg: [u8; 3],
        canvas: &mut [u8],
    ) -> Result<()> {
        // Pre-fill canvas with background color (swizzled to BGRA)
        fill_solid_color(canvas, bg);

        let src_aspect = self.width as f64 / self.height as f64;
        let dst_aspect = target_w as f64 / target_h as f64;

        let (fit_w, fit_h) = if src_aspect > dst_aspect {
            let w = target_w;
            let h = ((target_w as f64 / src_aspect).round() as u32).min(target_h);
            (w, h)
        } else {
            let h = target_h;
            let w = ((target_h as f64 * src_aspect).round() as u32).min(target_w);
            (w, h)
        };

        let resized_rgba = self.resize_simd(fit_w, fit_h)?;

        let offset_x = (target_w - fit_w) / 2;
        let offset_y = (target_h - fit_h) / 2;

        for y in 0..fit_h {
            let src_row = (y * fit_w) as usize * 4;
            let dst_row = ((offset_y + y) * target_w + offset_x) as usize * 4;

            for x in 0..fit_w {
                let s = src_row + (x as usize * 4);
                let d = dst_row + (x as usize * 4);

                canvas[d] = resized_rgba[s + 2];     // B
                canvas[d + 1] = resized_rgba[s + 1]; // G
                canvas[d + 2] = resized_rgba[s];     // R
                canvas[d + 3] = 0xFF;                // X
            }
        }
        Ok(())
    }

    /// STRETCH: Scales image directly to screen dimensions without preserving aspect ratio.
    fn render_stretch(&self, target_w: u32, target_h: u32, canvas: &mut [u8]) -> Result<()> {
        let resized_rgba = self.resize_simd(target_w, target_h)?;
        swizzle_rgba_to_xrgb(&resized_rgba, canvas);
        Ok(())
    }

    /// CENTER: Displays image 1:1 in the center of the screen, padding the borders.
    fn render_center(&self, target_w: u32, target_h: u32, bg: [u8; 3], canvas: &mut [u8]) {
        fill_solid_color(canvas, bg);

        let draw_w = self.width.min(target_w);
        let draw_h = self.height.min(target_h);

        let src_start_x = (self.width.saturating_sub(draw_w)) / 2;
        let src_start_y = (self.height.saturating_sub(draw_h)) / 2;

        let dst_start_x = (target_w.saturating_sub(draw_w)) / 2;
        let dst_start_y = (target_h.saturating_sub(draw_h)) / 2;

        for y in 0..draw_h {
            let src_row = ((src_start_y + y) * self.width + src_start_x) as usize * 4;
            let dst_row = ((dst_start_y + y) * target_w + dst_start_x) as usize * 4;

            for x in 0..draw_w {
                let s = src_row + (x as usize * 4);
                let d = dst_row + (x as usize * 4);

                canvas[d] = self.rgba[s + 2];
                canvas[d + 1] = self.rgba[s + 1];
                canvas[d + 2] = self.rgba[s];
                canvas[d + 3] = 0xFF;
            }
        }
    }

    /// TILE: Repeats the source image horizontally and vertically across the canvas.
    fn render_tile(&self, target_w: u32, target_h: u32, canvas: &mut [u8]) {
        for y in 0..target_h {
            let src_y = y % self.height;
            let src_row = (src_y * self.width) as usize * 4;
            let dst_row = (y * target_w) as usize * 4;

            for x in 0..target_w {
                let src_x = x % self.width;
                let s = src_row + (src_x as usize * 4);
                let d = dst_row + (x as usize * 4);

                canvas[d] = self.rgba[s + 2];
                canvas[d + 1] = self.rgba[s + 1];
                canvas[d + 2] = self.rgba[s];
                canvas[d + 3] = 0xFF;
            }
        }
    }

    /// Internal helper using fast_image_resize 5 SIMD resizer
    fn resize_simd(&self, dst_w: u32, dst_h: u32) -> Result<Vec<u8>> {
        let src_w = NonZeroU32::new(self.width).context("Invalid image width 0")?;
        let src_h = NonZeroU32::new(self.height).context("Invalid image height 0")?;
        let src_image = ImageRef::new(src_w.get(), src_h.get(), &self.rgba, PixelType::U8x4)
            .context("Failed to construct source image ref")?;

        let mut dst_image = Image::new(dst_w, dst_h, PixelType::U8x4);
        let mut resizer = Resizer::new();
        let mut options = ResizeOptions::default();
        options.algorithm = fast_image_resize::ResizeAlg::Convolution(FilterType::Lanczos3);

        resizer
            .resize(&src_image, &mut dst_image, &options)
            .context("SIMD resize operation failed")?;

        Ok(dst_image.into_vec())
    }
}

/// Swizzles an entire buffer of RGBA pixels into host-endian XRGB8888 (BGRA in memory).
fn swizzle_rgba_to_xrgb(rgba: &[u8], xrgb: &mut [u8]) {
    assert_eq!(rgba.len(), xrgb.len());
    for (src, dst) in rgba.chunks_exact(4).zip(xrgb.chunks_exact_mut(4)) {
        dst[0] = src[2]; // Blue
        dst[1] = src[1]; // Green
        dst[2] = src[0]; // Red
        dst[3] = 0xFF;   // Opaque X
    }
}

/// Fills the canvas slice with a solid background color (swizzled to BGRA).
fn fill_solid_color(canvas: &mut [u8], color: [u8; 3]) {
    let [r, g, b] = color;
    for chunk in canvas.chunks_exact_mut(4) {
        chunk[0] = b;
        chunk[1] = g;
        chunk[2] = r;
        chunk[3] = 0xFF;
    }
}
```

---

### Step 4: Implement Wayland Layer-Shell State (`src/wayland.rs`)

`src/wayland.rs` houses all Wayland object delegates, per-output state tracking, buffer allocation via `SlotPool`, and surface lifecycle handling.

#### Critical SCTK 0.21.0 Breaking Change Notice
In SCTK versions prior to 0.21, applications were required to write multiple individual macros:
```rust
// OBSOLETE IN SCTK 0.21:
// delegate_compositor!(AppState);
// delegate_output!(AppState);
// delegate_shm!(AppState);
// delegate_layer!(AppState);
```
In **SCTK `0.21.0`+**, all individual dispatch implementations were consolidated into a single macro:
```rust
smithay_client_toolkit::delegate_dispatch2!(AppState);
smithay_client_toolkit::delegate_registry!(AppState);
```

#### Code Blueprint (`src/wayland.rs`)
```rust
use std::sync::Arc;
use log::{debug, error, info, warn};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler,
            LayerSurface, LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{
        slot::SlotPool,
        Shm, ShmHandler,
    },
};
use wayland_client::{
    globals::GlobalList,
    protocol::{wl_output, wl_shm, wl_surface},
    Connection, QueueHandle,
};

use crate::cli::Args;
use crate::render::LoadedImage;

/// Represents an active wallpaper surface for a specific physical monitor.
pub struct OutputSurface {
    pub output: wl_output::WlOutput,
    pub layer_surface: LayerSurface,
    pub pool: SlotPool,
    pub width: u32,
    pub height: u32,
    pub scale_factor: i32,
    pub configured: bool,
}

/// Central application state holding Wayland globals, output tracking, and image data.
pub struct AppState {
    pub registry_state: RegistryState,
    pub output_state: OutputState,
    pub compositor_state: CompositorState,
    pub shm: Shm,
    pub layer_shell: LayerShell,

    pub surfaces: Vec<OutputSurface>,
    pub image: Arc<LoadedImage>,
    pub args: Args,
    pub exit: bool,
}

impl AppState {
    pub fn new(
        globals: &GlobalList,
        qh: &QueueHandle<Self>,
        image: Arc<LoadedImage>,
        args: Args,
    ) -> Result<Self, anyhow::Error> {
        let registry_state = RegistryState::new(globals);
        let output_state = OutputState::new(globals, qh);
        let compositor_state = CompositorState::bind(globals, qh)?;
        let shm = Shm::bind(globals, qh)?;
        let layer_shell = LayerShell::bind(globals, qh)?;

        Ok(Self {
            registry_state,
            output_state,
            compositor_state,
            shm,
            layer_shell,
            surfaces: Vec::new(),
            image,
            args,
            exit: false,
        })
    }
}

// SCTK 0.21 Dispatch Macros
smithay_client_toolkit::delegate_dispatch2!(AppState);
smithay_client_toolkit::delegate_registry!(AppState);

impl ProvidesRegistryState for AppState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

impl ShmHandler for AppState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl OutputHandler for AppState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let info = match self.output_state.info(&output) {
            Some(info) => info,
            None => return,
        };

        // Filter by monitor name if requested via --output
        if let Some(target) = &self.args.output {
            if let Some(name) = &info.name {
                if name != target {
                    debug!("Skipping monitor '{}' (does not match target '{}')", name, target);
                    return;
                }
            }
        }

        info!("Creating wallpaper surface for output: {:?}", info.name);

        let wl_surface = self.compositor_state.create_surface(qh);

        // Make surface click-through by setting an empty input region
        if let Ok(region) = Region::new(&self.compositor_state) {
            wl_surface.set_input_region(Some(region.wl_region()));
        }

        let layer_surface = self.layer_shell.create_layer_surface(
            qh,
            wl_surface,
            Layer::Background,
            Some("bgeazylax-wallpaper"),
            Some(&output),
        );

        layer_surface.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer_surface.set_size(0, 0);

        // Crucial: Initial commit to initiate the compositor configure handshake!
        layer_surface.commit();

        let pool = SlotPool::new(4096, &self.shm).expect("Failed to create SlotPool");

        self.surfaces.push(OutputSurface {
            output,
            layer_surface,
            pool,
            width: 0,
            height: 0,
            scale_factor: info.scale_factor.max(1),
            configured: false,
        });
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if let Some(info) = self.output_state.info(&output) {
            if let Some(surf) = self.surfaces.iter_mut().find(|s| s.output == output) {
                let new_scale = info.scale_factor.max(1);
                if surf.scale_factor != new_scale {
                    info!("Scale factor changed for output {:?} to {}", info.name, new_scale);
                    surf.scale_factor = new_scale;
                }
            }
        }
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        info!("Output destroyed; tearing down associated wallpaper surface");
        self.surfaces.retain(|s| s.output != output);
    }
}

impl LayerShellHandler for AppState {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        info!("Layer surface closed by compositor");
        self.surfaces.retain(|s| s.layer_surface != *layer);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let (logical_w, logical_h) = configure.new_size;

        // Guard against zero-sized configure events
        if logical_w == 0 || logical_h == 0 {
            warn!("Received (0, 0) configure event; deferring render");
            return;
        }

        let surf = match self.surfaces.iter_mut().find(|s| s.layer_surface == *layer) {
            Some(s) => s,
            None => return,
        };

        surf.width = logical_w;
        surf.height = logical_h;
        surf.configured = true;

        // Compute physical dimensions taking HiDPI scale factor into account
        let phys_w = logical_w * surf.scale_factor as u32;
        let phys_h = logical_h * surf.scale_factor as u32;
        let stride = phys_w * 4;

        // Inform the compositor of our buffer scale
        surf.layer_surface.wl_surface().set_buffer_scale(surf.scale_factor);

        // Allocate buffer from the SCTK SlotPool
        let (buffer, canvas) = match surf.pool.create_buffer(
            phys_w as i32,
            phys_h as i32,
            stride as i32,
            wl_shm::Format::Xrgb8888,
        ) {
            Ok(res) => res,
            Err(e) => {
                error!("Failed to allocate SlotPool buffer: {:?}", e);
                return;
            }
        };

        // Render and swizzle the image into the shared memory canvas
        if let Err(e) = self.image.render_to_canvas(
            phys_w,
            phys_h,
            self.args.mode,
            self.args.color,
            canvas,
        ) {
            error!("Error rendering image to canvas: {:?}", e);
            return;
        }

        // Attach buffer, damage the full surface area, and commit the frame
        buffer.attach_to(surf.layer_surface.wl_surface())
            .expect("Buffer attach failed");
        surf.layer_surface.wl_surface().damage_buffer(0, 0, phys_w as i32, phys_h as i32);
        surf.layer_surface.commit();

        debug!("Presented frame on surface: {}x{} (scale {})", phys_w, phys_h, surf.scale_factor);
    }
}

impl CompositorHandler for AppState {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if let Some(surf) = self.surfaces.iter_mut().find(|s| s.layer_surface.wl_surface() == surface) {
            info!("Surface scale factor changed to {}", new_factor);
            surf.scale_factor = new_factor.max(1);
            // If surf.configured is already true, trigger a redraw with the new physical dimensions
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
        // Output rotations can be handled here if needed in future iterations
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        // Frame callbacks are not needed for static wallpaper rendering
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {}

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {}
}
```

---

### Step 5: Wire Up the Daemon Event Loop (`src/main.rs`)

`src/main.rs` brings all components together. It opens the Wayland connection, establishes the `calloop` event loop, registers signal handlers, and executes the event loop.

#### Code Blueprint (`src/main.rs`)
```rust
mod cli;
mod render;
mod wayland;

use std::sync::Arc;
use anyhow::{Context, Result};
use calloop::{signals::{Signal, Signals}, EventLoop};
use clap::Parser;
use log::info;
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use wayland_client::{globals::registry_queue_init, Connection};

use crate::cli::Args;
use crate::render::LoadedImage;
use crate::wayland::AppState;

fn main() -> Result<()> {
    // 1. Initialize logging from RUST_LOG environment variable
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // 2. Parse command-line flags
    let args = Args::parse();
    info!("Starting bgEasyLax wallpaper daemon...");
    info!("Image path: {:?}", args.image);
    info!("Scale mode: {:?}", args.mode);

    // 3. Pre-load and decode the source image into memory once
    let image = Arc::new(
        LoadedImage::load(&args.image)
            .with_context(|| format!("Failed to load wallpaper image: {:?}", args.image))?
    );
    info!("Loaded source image: {}x{} pixels", image.width, image.height);

    // 4. Connect to the Wayland display socket
    let conn = Connection::connect_to_env()
        .context("Failed to connect to Wayland compositor. Is WAYLAND_DISPLAY set?")?;

    // 5. Query registry globals and initialize the event queue
    let (globals, event_queue) = registry_queue_init::<AppState>(&conn)
        .context("Failed to retrieve Wayland registry globals")?;
    let qh = event_queue.handle();

    // 6. Instantiate AppState (binds wl_compositor, wl_shm, zwlr_layer_shell_v1, wl_output)
    let mut state = AppState::new(&globals, &qh, image, args)
        .context("Failed to bind required Wayland protocol extensions. Note: GNOME is not supported.")?;

    // 7. Setup calloop EventLoop
    let mut event_loop: EventLoop<AppState> = EventLoop::try_new()
        .context("Failed to create calloop event loop")?;
    let loop_handle = event_loop.handle();

    // 8. Register the Wayland event source with calloop
    WaylandSource::new(conn, event_queue)
        .insert(loop_handle.clone())
        .map_err(|e| anyhow::anyhow!("Failed to register Wayland source with calloop: {:?}", e))?;

    // 9. Register Unix signal handlers (SIGINT, SIGTERM) for graceful shutdown
    let signals = Signals::new(&[Signal::SIGINT, Signal::SIGTERM])
        .context("Failed to bind Unix signal listener")?;
    loop_handle
        .insert_source(signals, |event, _, app_state| {
            info!("Received signal {:?}; initiating graceful shutdown...", event.signal());
            app_state.exit = true;
        })
        .map_err(|e| anyhow::anyhow!("Failed to insert signal source into calloop: {:?}", e))?;

    info!("bgEasyLax is running. Waiting for output events...");

    // 10. Main daemon loop: sleeps at ~0% CPU until socket data or signals arrive
    while !state.exit {
        event_loop.dispatch(None, &mut state)
            .context("Error encountered during event loop dispatch")?;
    }

    info!("bgEasyLax terminated cleanly.");
    Ok(())
}
```

---

### Step 6: Build, Run & Verification Checklist

#### 1. Build Verification
```bash
# Verify compilation and clippy lints
cargo check
cargo clippy -- -D warnings
cargo build --release
```

#### 2. Running the Test Fixture
```bash
# Run with default 'fill' mode using the included test-image.png
RUST_LOG=debug cargo run -- --image test-image.png --mode fill

# Test with letterboxed 'fit' mode and custom blue background
cargo run -- --image test-image.png --mode fit --color "#0f2042"

# Test 1:1 pixel center mode
cargo run -- --image test-image.png --mode center --color "#1e1e2e"

# Test repeating tile mode
cargo run -- --image test-image.png --mode tile

# Target a specific monitor only (e.g., DP-1)
cargo run -- --image test-image.png --output DP-1
```

#### 3. Verification Checklist Matrix
- [ ] **Single Monitor**: Wallpaper renders instantly on launch; correct aspect ratio; no distortion.
- [ ] **Multi-Monitor**: All attached displays receive wallpaper automatically.
- [ ] **Filter Check**: Passing `--output <NAME>` only paints on the designated display.
- [ ] **All 5 Scaling Modes**:
  - `fill`: Screen completely covered, centered cropping, no black bars.
  - `fit`: Full image visible, background color cleanly fills letterbox regions.
  - `stretch`: Image fills entire screen directly.
  - `center`: Unscaled image in center, bordered by background color.
  - `tile`: Pattern tiles seamlessly across width and height.
- [ ] **HiDPI Display**: On displays with integer scale 2 or 3, pixels are crisp (no blur from compositor scaling).
- [ ] **Hotplugging**: Unplugging or plugging in a second monitor updates surfaces dynamically without crashing.
- [ ] **Clean Exit**: Pressing `Ctrl+C` or sending `kill -TERM <pid>` logs a shutdown message and exits cleanly with return code 0.
- [ ] **Resource Consumption**: Verify with `top` or `ps aux | grep bgEasyLax` that CPU usage remains at **0.0%** once the initial frame is presented.
- [ ] **Incompatible Compositor Check**: Running under pure GNOME outputs a clear error message stating that `zwlr_layer_shell_v1` was not found.

---

## 5. Key Edge Cases & Pitfalls to Watch Out For

### 5.1 Zero-Sized `configure` Events `(0, 0)`
- **The Issue**: Under certain compositors (or when an output is transitioning between power modes or being disconnected), the compositor may emit a `configure` event with `width = 0` or `height = 0`.
- **The Pitfall**: Attempting to allocate a `SlotPool` buffer with dimension 0 results in a fatal Wayland protocol error (`wl_shm::error::invalid_stride` or `invalid_size`), terminating the client.
- **The Solution**: In `LayerShellHandler::configure`, always add a guard clause:
  ```rust
  if logical_w == 0 || logical_h == 0 {
      return;
  }
  ```

### 5.2 Output Transformations (`wl_output::Transform`)
- **The Issue**: If a monitor is rotated 90° or 270° (portrait mode), the compositor reports logical width and height already swapped in `configure`.
- **The Solution**: Because we rely on the dimensions given by `configure(new_size.0, new_size.1)`, our rendering logic automatically targets the rotated dimensions. The `FastImageResize` step seamlessly crops or fits to portrait aspect ratios without needing manual 90° matrix rotations.

### 5.3 `SIGPIPE` & Abrupt Compositor Disconnect
- **The Issue**: If the Wayland compositor crashes or restarts, the client's socket connection will close. Writing to a broken Unix socket generates a `SIGPIPE` signal, which terminates Rust processes by default without running destructors.
- **The Solution**: `wayland-client` automatically sets `MSG_NOSIGNAL` on socket operations. `calloop` will detect `POLLHUP` on the Wayland file descriptor and return an error from `event_loop.dispatch()`, allowing `main()` to exit gracefully.

### 5.4 Memory Leaks & Redundant Buffers
- **The Issue**: Wallpapers are static. Keeping multiple intermediate resized images or stale buffers in memory wastes RAM.
- **The Solution**:
  - `SlotPool` reuses the same memory pages across reconfiguration events if the monitor resolution does not increase.
  - Intermediate RGBA vectors produced during resizing are dropped immediately after swizzling into the shared memory slice.

---

## 6. Future Roadmap (Where to Take `bgEasyLax` Next)

### 6.1 Fractional Scaling (`wp_fractional_scale_manager_v1` + `wp_viewporter`)
- **Concept**: Wayland standard integer scaling (`set_buffer_scale(2)`) cannot represent display scales such as 125%, 150%, or 175% without compositor downsampling.
- **Implementation**:
  - Bind `wp_fractional_scale_manager_v1` to receive exact 1/120th fractional scales.
  - Bind `wp_viewporter` (`wp_viewport`) to instruct the compositor to display a physical pixel buffer mapped to fractional logical dimensions.

### 6.2 Live Wallpaper Switching via Unix Domain Socket IPC
- **Concept**: Allow users to change wallpapers or query current daemon status without restarting the process (similar to `swww` or `awww`).
- **Implementation**:
  - Bind a Unix domain socket at `$XDG_RUNTIME_DIR/bgeazylax.sock`.
  - Register the listening socket with `calloop` via `calloop::generic::Generic`.
  - Implement a secondary CLI mode (`bgeazylax set /path/to/new.jpg --mode fill`) that connects to the socket and sends commands.
  - Trigger smooth fade or wipe transitions between frames.

### 6.3 Real-Time Animated & Parallax Wallpapers (GPU Acceleration)
- **Concept**: Bring back the original vision of `bgEasyLax`: a dynamic wallpaper that responds to webcam head-tracking or mouse movement with a real-time parallax depth effect.
- **Implementation**:
  - Transition from CPU shared memory (`wl_shm`) to hardware-accelerated GPU rendering using `wayland-egl` with OpenGL ES 3.0 / Vulkan / `wgpu`.
  - Request compositor frame callbacks via `wl_surface::frame` to drive a 60/120/144 FPS animation loop synchronized with monitor VSync.
  - Run the OpenCV webcam facial-landmark detector on a dedicated background worker thread, passing real-time 2D head-offset coordinates `(dx, dy)` over a lock-free channel to shift multi-plane foreground/background depth layers.
