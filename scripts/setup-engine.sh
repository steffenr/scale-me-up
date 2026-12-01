#!/usr/bin/env bash
# Install the optional Kandinsky runtime used by the Rust studio.
#
# This script installs Python packages only. It deliberately does not download
# model weights: the studio never bundles or fetches the model. Download the
# snapshot yourself and choose its folder in the studio settings.
set -euo pipefail
cd "$(dirname "$0")/.."

PYTHON_VERSION="${SMU_PYTHON_VERSION:-3.13}"
VENV="${SMU_VENV:-engine/.venv}"
REVISION="${SMU_MODEL_REVISION:-44f95143faaac940723baba66e82ad01e8f0cba7}"

if ! command -v uv >/dev/null 2>&1; then
  echo "uv is required: https://docs.astral.sh/uv/getting-started/installation/" >&2
  exit 1
fi

echo "→ creating $VENV (Python $PYTHON_VERSION)"
uv venv --python "$PYTHON_VERSION" "$VENV"

PY="$VENV/bin/python"
if [ ! -x "$PY" ]; then
  PY="$VENV/Scripts/python.exe"
fi

echo "→ installing PyTorch"
if [ -n "${TORCH_INDEX_URL:-}" ]; then
  uv pip install --python "$PY" --index-url "$TORCH_INDEX_URL" torch
else
  uv pip install --python "$PY" torch
fi

echo "→ installing Diffusers and the ImageSR pipeline"
uv pip install --python "$PY" \
  "diffusers>=0.41" "transformers>=5.20,<6" "accelerate>=0.31" \
  "huggingface-hub>=1.32,<2" "Pillow>=10" "numpy>=1.26" "safetensors>=0.8" \
  "git+https://github.com/kandinskylab/kandinsky-image-sr.git"

echo
echo "✓ Kandinsky runtime ready"
echo
echo "The model weights are not included and were not downloaded."
echo "Download the snapshot once, then choose that folder in Settings → Model folder:"
echo
echo "  $VENV/bin/hf download kandinskylab/Kandinsky-ImageSR-2.0 \\"
echo "    --revision $REVISION \\"
echo "    --local-dir ~/Models/Kandinsky-ImageSR-2.0"
echo