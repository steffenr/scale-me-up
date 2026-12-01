# AGENTS.md

Working notes for coding agents and contributors. Read `README.md` for the user-facing
setup and `DESIGN.md` for the visual system before changing the studio.

## Hard rules

1. **Never bundle the model.** Do not add `.safetensors`, the Hugging Face snapshot, a
   model downloader, or an automatic model install path to the app, the Tauri bundle, the
   repository, or the installer. The user downloads the snapshot and selects the folder
   in **Studio settings → Model folder**. The app only reads that folder in place.
2. **No seed, no randomness.** The Kandinsky pipeline is deterministic. Do not add
   sampling randomness, a seed control, or a hidden nondeterministic path. Identical source
   bytes, crop and settings must produce identical RGB bytes and the same SHA-256.
3. **One neural model for now.** The `engine` setting is `auto`, `kandinsky` or
   `classical` (Lanczos). Kandinsky ImageSR 2.0 is the only neural model wired in. Do not
   add a model dropdown that implies other neural models work until a real adapter exists.
4. **The cache key is a contract.** Runtime id, source hash, crop, scale, creativity, tile
   size and overlap identify a rendered crop. Do not change its inputs without invalidating
   old cache entries and updating the determinism tests.
5. **The browser is the source of truth for UI.** There is no frontend build step. Edit
   `web/` directly and rebuild the binary so `rust-embed` picks up the changes.
6. **English UI, German conversation.** User-facing strings are English. Reply to the user
   in German when they write in German.

## Repository map

```text
crates/scalemeup-core/       settings, geometry, cropping, Lanczos, cache key
crates/scalemeup-server/     axum API, projects, jobs, cache, renderer, engine manager
engine/kandinsky_worker.py   resident official Diffusers pipeline, JSON-lines protocol
engine/pyproject.toml        Python 3.13 / torch / diffusers runtime
web/                         vanilla HTML, CSS and ES modules; canvas UI
src-tauri/                   thin native shell; starts the server in-process
scripts/setup-engine.sh      optional Python runtime setup (no weights)
data/                        default browser-server data dir (gitignored)
```

The Tauri app is a separate workspace in `src-tauri/`. The root workspace contains only
`scalemeup-core` and `scalemeup-server`.

## Commands

```bash
# Fast checks
cargo check --workspace
cargo test --workspace
node --check web/app.js

# Browser studio (rebuild embeds web/)
cargo build --release -p scalemeup-server
./target/release/scale-me-up --port 7777 --data ./data
# open http://127.0.0.1:7777

# Desktop development and bundle
cargo tauri dev
cargo tauri build --bundles app
# → src-tauri/target/release/bundle/macos/scale me up.app

# Optional Python runtime (no model weights)
./scripts/setup-engine.sh
```

The release server binary is `target/release/scale-me-up`. The `.app` uses a random
loopback port, not `7777`.

## Architecture in one pass

- The Tauri shell starts `scalemeup-server` in-process on a free loopback port and opens one
  window. There is no sidecar server and no Python in the bundle.
- The server owns projects, the single-thread job queue, the content-addressed PNG cache,
  settings and model-folder state.
- The Python worker owns only the model forward pass. It keeps the transformer resident and
  speaks JSON lines over stdin/stdout. Rust never imports torch.
- `web/` is served by the same axum server. It draws the source, selection and previews
  on a canvas; all persistence goes through the small `/api` surface.
- Project data lives in `<data>/projects/<id>/`; tiles live in `<data>/cache/`. `studio.json`
  stores the selected model folder and export settings. The model folder is not copied.
- Full renders can be auto-saved as JPEG or PNG. That copy is an export, not the canonical
  result: the project keeps its lossless PNG, and previews are never exported.

## Determinism and cache

- Source bytes are hashed. The runtime id and model revision label are part of the key.
- The official pipeline uses 26 fixed timesteps for ×4 and a fixed ×2 timestep. Creativity
  selects a baked modulation value; it is not a random seed.
- Rendering is tiled at 1024 px with a 25% default overlap and blended seams. Full renders
  are assembled by Rust; previews render the crop only.
- A cache hit must return the exact PNG bytes and hash. Do not replace a hit with a
  "close enough" resize, and do not silently switch engines.

## Model and runtime rules

- Model folder validation looks for `model_index.json`, `transformer/` and `vae/`.
- The app must work without the model, Python or a GPU: the status becomes **Lanczos
  fallback** and the UI says so. `auto` may fall back; explicit `kandinsky` must not.
- Keep `find_python` from canonicalizing the venv symlink. `engine/.venv/bin/python` is a
  symlink to the base uv interpreter; resolving it bypasses `pyvenv.cfg` and loses torch.
- `find_worker` may canonicalize the worker path. Do not conflate the two.
- On Apple silicon, BF16 CUDA autocast is unavailable. `engine/kandinsky_worker.py` has a
  narrow MPS shim for the baked modulation path. Keep it opt-in on MPS and preserve
  byte-identical output; do not relax it for CUDA.
- `HF_HUB_DISABLE_XET=1` works around stalled Xet downloads. Never make the app perform
  that download.

## UI conventions

- No framework, bundler or npm dependency. Plain ES modules and CSS custom properties.
- The layout is a two-column studio: canvas stage and settings, with a run filmstrip.
- A drawn region is a preview tool only. Preview renders that crop; Render always uses the
  complete image and the global settings. Do not reintroduce layers or per-region state.
- Use the existing tokens in `web/styles.css`; do not introduce a second palette.
- New controls need a real state change, a disabled state and an accessible label. Avoid
  decorative controls that do nothing.
- Explanations are inline, not modal-only: an info button with `data-hint` opens the shared
  tooltip; `?` or the topbar button opens the field guide (`#helpDialog`). Keep hints one or
  two sentences and specific to the control.
- Do not claim shortcuts that do not exist. Current shortcuts: `F`, `1`, `P`,
  `Cmd/Ctrl+Enter`, `Space`, `Esc`, `?`.
- The tooltip is a singleton. It moves into an open `<dialog>` when needed because dialogs
  live in the browser top layer; keep that behavior or hints inside dialogs will disappear
  behind the backdrop.
- Respect `prefers-reduced-motion`. Do not add autoplay or looping decoration.
- The queue is one visible list: running first, queued FIFO, then recent finished/error/
  skipped rows. Each row shows its own progress. Only `queued` work has a Skip action;
  never imply that the running render can be interrupted.
- Rebuild after editing `web/`: assets are embedded with `rust-embed` and served `no-cache`.

## Tests and verification

- `cargo test --workspace` must pass.
- `cargo check --workspace` should be warning-free.
- `node --check web/app.js` must pass.
- For UI changes, verify in a browser at desktop and narrow widths, and verify the Tauri
  bundle after `cargo tauri build --bundles app` if the change affects the shell.
- A cache/determinism change needs a repeated render check with the same settings and a
  hash comparison, not just a visual check.

## Common failure modes

- **`The baked modulation bundle requires BF16 CUDA autocast`** — the worker is running the
  CUDA-only baked path without the MPS shim. Check `SMU_DEVICE` and the shim.
- **Engine says installed but torch is missing** — `find_python` was canonicalized past the
  venv symlink.
- **UI change not visible in the app** — the binary still embeds the old `web/`. Rebuild.
- **Downloads do nothing in the native window** — the WKWebView needs the download handler
  in `src-tauri/src/lib.rs`; do not remove it.
- **Drag and drop does nothing in the native window** — the Tauri drag-drop handler must stay
  disabled so HTML5 drag events reach the page.
- **Bundle identifier ending in `.app`** — macOS rejects it. Keep
  `studio.scalemeup.studio`.

## Change checklist

- [ ] Does this keep the model out of the app?
- [ ] Does it preserve deterministic output and the cache key?
- [ ] Does it still run without Python or a model folder?
- [ ] Are new controls labeled and keyboard reachable?
- [ ] Are help/hints accurate, with no imaginary shortcuts or model support?
- [ ] `cargo test --workspace`, `cargo check --workspace`, `node --check web/app.js`.
- [ ] Rebuilt the binary/app if `web/`, `src-tauri/` or embedded assets changed.
