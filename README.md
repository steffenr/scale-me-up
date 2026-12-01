# scale me up

A local, deterministic image upscaler for artists. Drop an image in, drag a region,
try settings on just that region, then render the whole picture. Projects, jobs and
results stay on your machine.

The reconstruction engine is [Kandinsky ImageSR 2.0](https://huggingface.co/kandinskylab/Kandinsky-ImageSR-2.0),
wrapped in a small Rust server with a plain web UI. It runs in your browser or as a
native desktop window. There is no ComfyUI graph, no node editor and no cloud round-trip.

See [DESIGN.md](DESIGN.md) for the visual system and [AGENTS.md](AGENTS.md) for the
engineering contract. The in-app **Help** covers the same artist workflow and limits.

## What is in the box

- **Region-first workflow** — draw a rectangle, preview at ×1/×2/×4, compare before/after,
  then commit the full image. The region is a preview tool: Render always uses the full
  frame with the same settings.
- **Creativity variations** — select several creativity levels for the same region and
  queue them with one click. Only creativity changes; compare the previews in Runs and
  keep the one that fits.
- **Visible render queue** — every preview, variation and full render waits in one
  single-thread queue. Open **Queue** beside Runs to see each image's stage and progress.
  Images that have not started can be skipped; the current render always finishes first.
- **Configurable output** — full renders can be auto-saved as JPEG or PNG, with a chosen
  folder and JPEG quality. Previews stay internal. The setting lives in Studio settings.
- **Deterministic by construction** — no random seed. Identical source, crop and settings
  produce the same PNG bytes. The SHA-256 hash is shown with every result.
- **Content-addressed cache** — engine work is keyed by runtime, source hash, crop and
  settings. A hit is a real pixel-for-pixel match, not an approximation.
- **Classical fallback** — Lanczos 3 via the Rust `image` crate is always available when
  the Python runtime or the model is not installed.
- **Your model, your folder** — the app does not bundle the weights and never downloads
  them. You download the snapshot once and point the studio at that directory.
- **Desktop or browser** — the same local studio runs as a Tauri window or as a localhost
  web app. Nothing is sent to a remote service.

## Requirements

- Rust 1.80+ for the server; Rust 1.92+ and the Tauri 2 CLI for the desktop shell
- macOS, Windows or Linux for the browser; the `.app` bundle is built on macOS
- [uv](https://docs.astral.sh/uv/) and Python 3.13 for the optional model runtime
- The model snapshot downloaded separately by you (~8 GB). The studio reads it in place;
  it does not copy or install it into this repository.
- Enough memory for the 7.39 GiB BF16 transformer: 16 GB unified memory is a sensible
  minimum on Apple silicon; CUDA GPUs need comparable VRAM
- ~12 GB disk for the Python environment and the model folder

The official model is built for **BF16 CUDA** and its baked modulation path enforces that.
On Apple silicon the worker routes the same baked tables through the ordinary block path
and runs BF16 on MPS. In local tests the compatibility path produced byte-identical PNGs
to the same baked tables run through the ordinary block path; it is enabled automatically
only on MPS. CUDA is used natively when present.

## Quick start

### Native desktop app (recommended)

```bash
# 1. Install the Tauri CLI once
cargo install tauri-cli --version '^2'

# 2. Optional: PyTorch, Diffusers and the official pipeline (no weights)
./scripts/setup-engine.sh

# 3. Download the model snapshot yourself (once)
engine/.venv/bin/hf download kandinskylab/Kandinsky-ImageSR-2.0 \
  --revision 44f95143faaac940723baba66e82ad01e8f0cba7 \
  --local-dir ~/Models/Kandinsky-ImageSR-2.0

# 4. Start the desktop app in development
cargo tauri dev

# 5. Build a double-clickable macOS app
cargo tauri build --bundles app
# → src-tauri/target/release/bundle/macos/scale me up.app
```

The desktop shell runs the existing axum server in-process on a free loopback port and
opens a native window. There is no second server to start and no browser tab. On macOS the
app keeps its projects, cache, model folder and export settings in
`~/Library/Application Support/studio.scalemeup.studio/`; the browser server keeps them in
`./data/` unless you pass `--data`. Both can be redirected with `SMU_DATA`.

The **model folder is still chosen in the app** (Studio settings → Model folder) and is never
copied into the bundle. Python, PyTorch and the worker are **not bundled** in this thin
build: it uses the same `SMU_PYTHON` / `SMU_WORKER` discovery as the browser server, which
resolves to this checkout's `engine/.venv` and `engine/kandinsky_worker.py`. The `.app` is
small (about 14 MB) but tied to that runtime; making it standalone would mean bundling the
Python environment separately.

### Browser server

Complete steps 2–3 above once for the Python runtime and the model snapshot, then:

```bash
cargo build --release
./target/release/scale-me-up --open
# or: cargo run --release -- --open
```

Then open **Studio settings → Model folder** in the studio and choose
`~/Models/Kandinsky-ImageSR-2.0` (or wherever you downloaded it). The folder must contain
`model_index.json`, `transformer/` and `vae/` with their `.safetensors` weights. Once saved,
**Open folder** reveals it in your file manager, and the app reads the weights in place and
starts offline. The setting is stored in
`studio.json` inside the data directory (`data/` for the browser server, the app-data
directory for the desktop app); no weights are copied into the app or the data directory.

If the Hugging Face transfer stalls, retry the same command with
`HF_HUB_DISABLE_XET=1` in front of it.

For the browser server, use `--port` (default `7777`), `--bind` (default `127.0.0.1`)
and `--data` (default `./data`) as needed. Open <http://127.0.0.1:7777> if `--open` is
unavailable. The desktop app picks a free loopback port and does not need these flags.

Without a model folder or the Python environment the app still runs and labels the engine
**Lanczos fallback**. To force the fast fallback explicitly:

```bash
SMU_ENGINE=classical ./target/release/scale-me-up
```

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `SMU_ENGINE` | `auto` | `auto`, `kandinsky` or `classical` |
| `SMU_DATA` | platform data dir | Override the projects/cache directory (both modes) |
| `SMU_MODEL_REVISION` | `44f95143…` | Revision label used in the cache key and setup hint |
| `SMU_DEVICE` | `auto` | `mps`, `cuda` or `cpu` |
| `SMU_DTYPE` | `bfloat16` | `bfloat16`, `float16` or `float32` |
| `SMU_PYTHON` | `engine/.venv/bin/python` | Python interpreter |
| `SMU_WORKER` | `engine/kandinsky_worker.py` | Worker script |

The model folder and output settings are studio settings, not environment variables.
Edit them in **Studio settings**, or stop the app and edit `studio.json` in its data
directory (it is read at startup):

```json
{
  "model_dir": "/Users/you/Models/Kandinsky-ImageSR-2.0",
  "export": {
    "auto_save": true,
    "directory": "~/Pictures/scale me up",
    "format": "jpeg",
    "jpeg_quality": 92
  }
}
```

`format` is `jpeg` or `png`; `jpeg_quality` is 1–100. Auto-save applies only to
full renders, never previews or variations. The internal result stays a lossless PNG
in the project; auto-save writes a separate JPEG or PNG copy to the export folder.

## Architecture

```
Tauri window ──► web/ (vanilla ES modules, canvas)
                        │ HTTP on loopback
                        ▼
                 Rust axum server (in-process)
                        │
        ┌───────────────┴────────────────┐
        │ projects · jobs · queue · cache │
        │ JPEG/PNG auto-save              │
        └───────────────┬────────────────┘
                        │ JSON-lines protocol
                        ▼
           engine/kandinsky_worker.py
           official Diffusers pipeline
           persistent BF16 transformer
```

- `crates/scalemeup-core` — geometry, cropping, Lanczos resize, settings validation and
  the canonical cache key.
- `crates/scalemeup-server` — axum API, project store, single-thread job queue, renderer,
  engine manager and the embedded UI.
- `engine/kandinsky_worker.py` — keeps the model resident and runs one official forward
  pass per request. Rust owns everything else.
- `web/` — no build step. `rust-embed` ships the UI inside the server binary; the Tauri
  bundle also embeds it as a fallback. Edits require a rebuild (assets are served `no-cache`).
- `src-tauri/` — thin native shell. Starts the server in-process, opens one window, enforces
  a single instance and stops the server on exit. No Python or model is bundled.

Projects live in `<data>/projects/<id>/` (`project.json`, `source.png`, results and previews).
Cache tiles live in `<data>/cache/`. A project references its source by hash, so moving the
folder does not change results. `studio.json` in that data directory stores the picked
model folder and the output/auto-save settings; it never contains model weights.

## Model support

This build wires exactly one neural model: **Kandinsky ImageSR 2.0**. The engine choice
is `auto`, `kandinsky` or `classical` (Lanczos). There is deliberately no model
selector that implies other neural upscalers work. A second model needs its own
adapter, parameter constraints and cache namespace; until then the app stays honest
about what it can run.

## Determinism and timing

Kandinsky is used without a seed. The pipeline is run in inference mode with fixed
timesteps and the requested creativity. Repeated local runs on the same machine produced
byte-identical PNGs; the server's second request for the same crop/settings is a cache hit
in tens of milliseconds. Hashes are SHA-256 over the RGB bytes.

Timings depend entirely on hardware. The published 46 s / 3.5 min / 91 s figures are for
data-centre CUDA GPUs with compiled kernels. On this development Mac (MPS, BF16, eager
PyTorch), a 1024×768 → 4096×3072 full render took **5m14s** (313.6 s, 20 internal tiles)
after a ~6–10 s model load. A 128 px region preview (512 px output) took **24.9 s**
including the first model load; later requests reuse the resident model. Use a region
preview while you iterate; the cache makes the final render repeatable.

## Development

```bash
cargo test --workspace   # core geometry, settings, jobs and server tests
cargo check --workspace  # should be warning-free
node --check web/app.js

# Desktop shell
cargo build --manifest-path src-tauri/Cargo.toml
cargo tauri dev
```

The API is intentionally small; see `crates/scalemeup-server/src/api.rs`. There are no
authentication or multi-user features: bind to localhost and treat `data/` as private.

## Licenses

The Rust studio and UI are MIT. The Kandinsky ImageSR transformer and pipeline are MIT;
the bundled VAE is Apache-2.0 from `black-forest-labs/FLUX.1-schnell`. See the model card
for upstream terms.