"""Worker for Meta SAM 3.1 point prompts on a single photographic frame."""

import contextlib
import importlib.metadata
import json
from pathlib import Path
import sys


UPSTREAM_COMMIT = "31cb7e624e4fe95301b1be1d4e809111593d2e45"
OBJECT_ID = 1


def load_runtime():
    try:
        direct_url = importlib.metadata.distribution("sam3").read_text("direct_url.json")
        revision = json.loads(direct_url or "{}").get("vcs_info", {}).get("commit_id")
        if revision != UPSTREAM_COMMIT:
            raise RuntimeError(f"install the SAM source at commit {UPSTREAM_COMMIT}")

        import numpy as np
        import PIL
        import torch
        import torchvision
        from sam3.model_builder import build_sam3_multiplex_video_predictor

        if not torch.cuda.is_available() or not torch.cuda.is_bf16_supported(including_emulation=False):
            raise RuntimeError("SAM 3.1 requires a CUDA device with bfloat16 support")
    except (ImportError, RuntimeError) as error:
        print(error, file=sys.stderr)
        raise SystemExit(3) from error

    return np, PIL, torch, torchvision, build_sam3_multiplex_video_predictor


def segment(request):
    np, pillow, torch, torchvision, build_predictor = load_runtime()
    seed = request["seed"] if request["seed"] is not None else 0
    torch.manual_seed(seed)

    width, height = request["width"], request["height"]
    positives, negatives = request["positive_points"], request["negative_points"]
    points = [[x / width, y / height] for x, y in positives + negatives]
    labels = [1] * len(positives) + [0] * len(negatives)

    predictor = build_predictor(
        checkpoint_path=request["checkpoint"],
        use_fa3=False,
        use_rope_real=True,
        compile=False,
        warm_up=False,
        async_loading_frames=False,
    )
    session = predictor.handle_request({"type": "start_session", "resource_path": request["image"]})
    answer = predictor.handle_request({
        "type": "add_prompt",
        "session_id": session["session_id"],
        "frame_index": 0,
        "points": points,
        "point_labels": labels,
        "obj_id": OBJECT_ID,
        "rel_coordinates": True,
    })
    output = answer["outputs"]
    matches = [] if output is None else np.flatnonzero(output["out_obj_ids"] == OBJECT_ID)
    if len(matches) == 0:
        print("SAM 3.1 did not select an object for the supplied points", file=sys.stderr)
        raise SystemExit(4)
    if len(matches) != 1 or answer["frame_index"] != 0:
        raise RuntimeError("SAM 3.1 returned an ambiguous object or frame")
    mask = np.asarray(output["out_binary_masks"][matches[0]])
    if mask.shape != (height, width) or mask.dtype != np.bool_:
        raise RuntimeError("SAM 3.1 returned a mask outside the input raster grid")
    Path(request["output"]).write_bytes((mask.astype(np.uint8) * 255).tobytes())

    image_size = predictor.model.image_size
    return {
        "preprocessing": {
            "input": {"format": "RGB8 PNG", "width": width, "height": height},
            "resize": {"width": image_size, "height": image_size, "filter": "Pillow bilinear"},
            "normalization": {"range": [0, 1], "mean": [0.5] * 3, "std": [0.5] * 3},
            "points": {"coordinates": "x / input width, y / input height", "values": points},
            "output_mapping": {"frame": "input raster", "transform": "identity"},
            "mask_resize": {"filter": "bilinear", "align_corners": False},
        },
        "settings": {
            "upstream_code_revision": UPSTREAM_COMMIT,
            "input_frame": 0,
            "object_id": OBJECT_ID,
            "point_labels": labels,
            "seed": seed,
            "foreground_logit": "> 0",
            "flash_attention_3": False,
            "real_rope": True,
            "compile": False,
            "autocast": "bfloat16",
            "tf32_matmul": torch.backends.cuda.matmul.allow_tf32,
            "tf32_cudnn": torch.backends.cudnn.allow_tf32,
            "runtime": {
                "python": sys.version.split()[0],
                "torch": torch.__version__,
                "torchvision": torchvision.__version__,
                "numpy": np.__version__,
                "pillow": pillow.__version__,
                "cuda": torch.version.cuda,
                "cudnn": torch.backends.cudnn.version(),
                "device": torch.cuda.get_device_name(),
                "device_capability": list(torch.cuda.get_device_capability()),
            },
        },
    }


if __name__ == "__main__":
    worker_request = json.load(sys.stdin)
    with contextlib.redirect_stdout(sys.stderr):
        result = segment(worker_request)
    print(json.dumps(result))
