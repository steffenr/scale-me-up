#!/usr/bin/env python3
"""Line-oriented worker around the official Kandinsky ImageSR 2.0 pipeline.

Everything outside the model forward pass belongs to the Rust studio. This
process does one thing: keep the 7.4 GiB transformer resident, reconstruct one
image per request, and report progress as JSON lines on stdout.

Protocol
--------
stdin  {"id":"…","cmd":"upscale","input":"/abs/in.png","output":"/abs/out.png",
        "scale":4,"creativity":4,"tile_size":1024,"overlap":0.25}
stdout {"type":"progress","id":"…","stage":"tiles","done":3,"total":16}
stdout {"type":"result","id":"…","width":4096,"height":3072,"ms":12345}
stdout {"type":"error","id":"…","message":"…"}
"""

from __future__ import annotations

import argparse
import json
import math
import os
import sys
import time
import traceback
from pathlib import Path

import torch


def emit(payload: dict) -> None:
    sys.stdout.write(json.dumps(payload, separators=(",", ":")) + "\n")
    sys.stdout.flush()


def status(stage: str, detail: str | None = None, done: int | None = None, total: int | None = None) -> None:
    payload = {"type": "status", "stage": stage}
    if detail:
        payload["detail"] = detail
    if done is not None:
        payload["done"] = done
    if total is not None:
        payload["total"] = total
    emit(payload)


def choose_device(requested: str) -> torch.device:
    requested = requested.strip().lower()
    if requested in ("", "auto"):
        if torch.cuda.is_available():
            return torch.device("cuda")
        if getattr(torch.backends, "mps", None) is not None and torch.backends.mps.is_available():
            return torch.device("mps")
        return torch.device("cpu")
    device = torch.device(requested)
    if device.type == "cuda" and not torch.cuda.is_available():
        raise RuntimeError("CUDA was requested but is not available")
    if device.type == "mps" and not (getattr(torch.backends, "mps", None) is not None and torch.backends.mps.is_available()):
        raise RuntimeError("MPS was requested but is not available")
    return device


def choose_dtype(requested: str, device: torch.device) -> torch.dtype:
    requested = requested.strip().lower()
    mapping = {
        "bf16": torch.bfloat16,
        "bfloat16": torch.bfloat16,
        "fp16": torch.float16,
        "float16": torch.float16,
        "fp32": torch.float32,
        "float32": torch.float32,
    }
    if requested == "auto":
        return torch.float32 if device.type == "cpu" else torch.bfloat16
    if requested not in mapping:
        raise RuntimeError(f"unknown dtype {requested!r}")
    dtype = mapping[requested]
    if device.type == "cpu" and dtype in (torch.bfloat16, torch.float16):
        return torch.float32
    return dtype


class Progress:
    def __init__(self) -> None:
        self.done = 0
        self.total = 0
        self.request_id: str | None = None

    def reset(self, request_id: str, total: int) -> None:
        self.done = 0
        self.total = max(0, total)
        self.request_id = request_id

    def advance(self, count: int) -> None:
        if not self.request_id:
            return
        self.done = min(self.total, self.done + max(1, count))
        emit(
            {
                "type": "progress",
                "id": self.request_id,
                "stage": "tiles",
                "done": self.done,
                "total": self.total,
            }
        )


PROGRESS = Progress()


class TableVisualModulation(torch.nn.Module):
    """Route the pre-baked modulation table through the ordinary block path.

    The upstream checkpoint stores the zero-text modulation as BF16 tables and
    guards them with a CUDA-autocast check. On Apple silicon the same table can
    be selected directly from the timestep embedding, which keeps the forward
    pass numerically equivalent while letting MPS run the model.
    """

    def __init__(self, table: torch.Tensor, time_table: torch.Tensor, model_dim: int) -> None:
        super().__init__()
        self.table = table
        self.time_table = time_table
        self.model_dim = model_dim

    def forward(self, time_embed: torch.Tensor) -> torch.Tensor:
        distance = (time_embed[:, None, :] - self.time_table[None, :, :]).abs().sum(dim=-1)
        indices = distance.argmin(dim=-1)
        values = self.table.index_select(0, indices)
        out = values.new_zeros((values.shape[0], 9 * self.model_dim))
        out[:, : 3 * self.model_dim] = values[:, : 3 * self.model_dim]
        out[:, 6 * self.model_dim :] = values[:, 3 * self.model_dim :]
        return out


def enable_mps_baked_compat(pipe, device: torch.device) -> bool:
    if device.type != "mps":
        return False
    transformer = getattr(pipe, "transformer", None)
    if transformer is None or not getattr(transformer.config, "baked_visual_modulation", False):
        return False
    model_dim = int(transformer.config.model_dim)
    for block in transformer.visual_transformer_blocks:
        table = block.visual_modulation_table
        if table is None:
            continue
        block.visual_modulation = TableVisualModulation(table, transformer.time_embed_table, model_dim)
        block.visual_modulation_table = None
    transformer.register_to_config(baked_visual_modulation=False)
    return True


def count_tiles(width: int, height: int, scale: int, tile_size: int, overlap: float) -> int:
    lq_tile = max(1, tile_size // scale)
    stride = max(1, int(lq_tile * (1.0 - overlap)))
    padded_w = max(width, lq_tile)
    padded_h = max(height, lq_tile)

    def positions(length: int) -> int:
        if length <= lq_tile:
            return 1
        count = math.ceil((length - lq_tile) / stride) + 1
        return max(1, count)

    return positions(padded_w) * positions(padded_h)


def install_progress_hook(pipe) -> None:
    """Count real transformer chunks without changing the pipeline math."""
    if getattr(pipe, "_scalemeup_progress_patched", False):
        return
    original = pipe._infer_tiles

    def wrapped(pixels, timestep, device, timestep_index=None):
        result = original(pixels, timestep, device, timestep_index)
        try:
            PROGRESS.advance(int(pixels.shape[0]))
        except Exception:
            pass
        return result

    pipe._infer_tiles = wrapped
    pipe._scalemeup_progress_patched = True


def load_pipeline(args):
    status("loading runtime")
    from kandinsky_image_sr import KandinskyImageSRPipeline

    device = choose_device(args.device)
    dtype = choose_dtype(args.dtype, device)
    model_path = Path(args.model)
    local = model_path.is_dir()
    kwargs = {"dtype": dtype}
    if local:
        kwargs["local_files_only"] = True
    elif args.revision:
        kwargs["revision"] = args.revision
    size = "local snapshot" if local else "Hugging Face release (7.39 GiB on first run)"
    status("loading model", size, 0, 1)
    started = time.time()
    pipe = KandinskyImageSRPipeline.from_pretrained(str(model_path) if local else args.model, **kwargs)
    pipe.to(device)
    compat = enable_mps_baked_compat(pipe, device)
    if hasattr(pipe, "set_progress_bar_config"):
        pipe.set_progress_bar_config(disable=True)
    install_progress_hook(pipe)
    elapsed = time.time() - started
    detail = f"{device.type} · {str(dtype).replace('torch.', '')}"
    if compat:
        detail += " · baked-table compat"
    status("ready", detail, 1, 1)
    emit(
        {
            "type": "ready",
            "device": device.type,
            "dtype": str(dtype).replace("torch.", ""),
            "compat": "mps-baked-table" if compat else None,
            "model": str(model_path) if local else args.model,
            "revision": None if local else args.revision,
            "load_ms": int(elapsed * 1000),
        }
    )
    return pipe, device


def save_png(image, output: str) -> None:
    output_path = Path(output)
    output_path.parent.mkdir(parents=True, exist_ok=True)
    try:
        from kandinsky_image_sr.png import save_png as fast_save

        fast_save(image, output_path)
    except Exception:
        image.save(output_path, format="PNG", compress_level=1)


def handle_upscale(pipe, request: dict) -> None:
    request_id = str(request.get("id", ""))
    input_path = request.get("input")
    output_path = request.get("output")
    if not input_path or not output_path:
        raise ValueError("input and output paths are required")
    scale = int(request.get("scale", 4))
    creativity = int(request.get("creativity", 4))
    tile_size = int(request.get("tile_size", 1024))
    overlap = float(request.get("overlap", 0.25))
    if scale not in (1, 2, 4):
        raise ValueError(f"unsupported scale {scale}")
    if not 0 <= creativity <= 8:
        raise ValueError("creativity must be 0..8")

    from PIL import Image

    with Image.open(input_path) as opened:
        image = opened.convert("RGB")
    width, height = image.size
    total = count_tiles(width, height, scale, tile_size, overlap)
    PROGRESS.reset(request_id, total)
    emit(
        {
            "type": "progress",
            "id": request_id,
            "stage": "starting",
            "done": 0,
            "total": total,
        }
    )
    started = time.time()
    with torch.inference_mode():
        result = pipe(
            image,
            upscale_factor=scale,
            creativity=creativity,
            tile_size=tile_size,
            overlap=overlap,
        )
    infer_ms = int((time.time() - started) * 1000)
    output = result.images[0]
    save_started = time.time()
    save_png(output, output_path)
    save_ms = int((time.time() - save_started) * 1000)
    PROGRESS.reset(request_id, 0)
    emit(
        {
            "type": "result",
            "id": request_id,
            "width": output.width,
            "height": output.height,
            "ms": infer_ms,
            "save_ms": save_ms,
        }
    )
    if torch.cuda.is_available():
        torch.cuda.empty_cache()
    elif getattr(torch.backends, "mps", None) is not None and torch.backends.mps.is_available():
        torch.mps.empty_cache()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--model", default="kandinskylab/Kandinsky-ImageSR-2.0")
    parser.add_argument("--revision", default="44f95143faaac940723baba66e82ad01e8f0cba7")
    parser.add_argument("--device", default="auto")
    parser.add_argument("--dtype", default="auto")
    args = parser.parse_args()

    os.environ.setdefault("PYTHONWARNINGS", "ignore")
    torch.set_grad_enabled(False)
    if torch.cuda.is_available():
        torch.backends.cudnn.benchmark = False
        torch.backends.cudnn.deterministic = True

    try:
        pipe, device = load_pipeline(args)
    except Exception as error:
        traceback.print_exc(file=sys.stderr)
        emit({"type": "error", "message": f"could not load the model: {error}"})
        return 1

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            request = json.loads(line)
        except Exception as error:
            emit({"type": "error", "message": f"invalid request: {error}"})
            continue
        command = request.get("cmd")
        request_id = str(request.get("id", ""))
        if command in ("ping", "health"):
            emit({"type": "result", "id": request_id, "ok": True, "device": device.type})
        elif command == "shutdown":
            emit({"type": "result", "id": request_id, "ok": True})
            return 0
        elif command == "upscale":
            try:
                handle_upscale(pipe, request)
            except Exception as error:
                traceback.print_exc(file=sys.stderr)
                emit({"type": "error", "id": request_id, "message": str(error)})
        else:
            emit({"type": "error", "id": request_id, "message": f"unknown command {command!r}"})
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
