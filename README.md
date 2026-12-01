# scale me up

A local, deterministic image upscaler for artists. Drop an image in, drag a region,
try settings on just that region, then render the whole picture. Projects, layers,
jobs and results stay on your machine.

The reconstruction engine is [Kandinsky ImageSR 2.0](https://huggingface.co/kandinskylab/Kandinsky-ImageSR-2.0),
wrapped in a small Rust server with a plain browser UI. There is no ComfyUI graph,
no node editor and no cloud round-trip.

## What is in the box

- **Region-first workflow** — draw a rectangle, preview at ×1/×2/×4, compare before/after,
  then commit the full image.
- **Layers** — keep a region as its own layer with independent scale, creativity, feather,
  opacity and visibility. Layers are composited into previews and final renders.
- **Creativity variations** — select several creativity levels for the same region and
  queue them with one click. Only creativity changes; compare the previews in Runs and
  keep the one that fits.
- **Deterministic by construction** — no random seed. Identical source, crop and settings
  produce the same PNG bytes. The SHA-256 hash is shown with every result.
- **Content-addressed cache** — engine work is keyed by runtime, source hash, crop and
  settings. A hit is a real pixel-for-pixel match, not an approximation.
- **Classical fallback** — Lanczos 3 via the Rust `image` crate is always available when
  the Python runtime or the model is not installed.
- **Your model, your folder** — the app does not bundle the weights and never downloads
  them. You download the snapshot once and point the studio at that directory.

## Requirements

- Rust 1.80+ (edition 2021)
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

```bash
# 1. Rust server + embedded UI
cargo build --release

# 2. Optional: PyTorch, Diffusers and the official pipeline (no weights)
./scripts/setup-engine.sh

# 3. Download the model snapshot yourself (once)
engine/.venv/bin/hf download kandinskylab/Kandinsky-ImageSR-2.0 \
  --revision 44f95143faaac940723baba66e82ad01e8f0cba7 \
  --local-dir ~/Models/Kandinsky-ImageSR-2.0

# 4. Start the studio and open the browser
./target/release/scale-me-up --open
# or: cargo run --release -- --open
```

Then open **Settings → Model folder** in the studio and choose
`~/Models/Kandinsky-ImageSR-2.0` (or wherever you downloaded it). The folder must contain
`model_index.json`, `transformer/` and `vae/` with their `.safetensors` weights. Once saved,
the app reads the weights in place and starts offline. The setting is stored in
`data/studio.json`; no weights are copied into the app or the data directory.

If the Hugging Face transfer stalls, retry the same command with
`HF_HUB_DISABLE_XET=1` in front of it.

Use `--port` (default `7777`), `--bind` (default `127.0.0.1`) and `--data` (default
`./data`) as needed. Open <http://127.0.0.1:7777> if `--open` is unavailable.

Without a model folder or the Python environment the app still runs and labels the engine
**Lanczos fallback**. To force the fast fallback explicitly:

```bash
SMU_ENGINE=classical ./target/release/scale-me-up
```

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `SMU_ENGINE` | `auto` | `auto`, `kandinsky` or `classical` |
| `SMU_MODEL_REVISION` | `44f95143…` | Revision label used in the cache key and setup hint |
| `SMU_DEVICE` | `auto` | `mps`, `cuda` or `cpu` |
| `SMU_DTYPE` | `bfloat16` | `bfloat16`, `float16` or `float32` |
| `SMU_PYTHON` | `engine/.venv/bin/python` | Python interpreter |
| `SMU_WORKER` | `engine/kandinsky_worker.py` | Worker script |

The model folder is a studio setting, not an environment variable. Edit it in the UI, or
stop the server and edit `data/studio.json` (it is read at startup):

```json
{
  "model_dir": "/Users/you/Models/Kandinsky-ImageSR-2.0"
}
```

## Architecture

```
web/ (vanilla ES modules, canvas) ── HTTP ── Rust axum server
                                                │
                            ┌───────────────────┴──────────────────┐
                            │ projects · jobs · cache · layers      │
                            │ content-addressed PNG cache           │
                            └───────────────────┬──────────────────┘
                                                │ JSON-lines protocol
                                                ▼
                                   engine/kandinsky_worker.py
                                   official Diffusers pipeline
                                   persistent BF16 transformer
```

- `crates/scalemeup-core` — geometry, masks, Lanczos resize, signed-origin compositing,
  settings validation and the canonical cache key.
- `crates/scalemeup-server` — axum API, project store, single-thread job queue, renderer,
  engine manager and the embedded UI.
- `engine/kandinsky_worker.py` — keeps the model resident and runs one official forward
  pass per request. Rust owns everything else.
- `web/` — no build step. `rust-embed` ships the UI inside the binary; edits require a
  rebuild (assets are served `no-cache`).

Projects live in `data/projects/<id>/` (`project.json`, `source.png`, results and previews).
Cache tiles live in `data/cache/`. A project references its source by hash, so moving the
folder does not change results. `data/studio.json` stores only the picked model folder.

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
cargo test          # core geometry, settings, mask and compositing tests
cargo check         # should be warning-free
node --check web/app.js
```

The API is intentionally small; see `crates/scalemeup-server/src/api.rs`. There are no
authentication or multi-user features: bind to localhost and treat `data/` as private.

## Licenses

The Rust studio and UI are MIT. The Kandinsky ImageSR transformer and pipeline are MIT;
the bundled VAE is Apache-2.0 from `black-forest-labs/FLUX.1-schnell`. See the model card
for upstream terms.