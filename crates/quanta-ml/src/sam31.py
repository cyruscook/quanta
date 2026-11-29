"""Worker for Meta SAM 3.1 point prompts on a single photographic frame."""

import contextlib
import importlib.metadata
import json
from pathlib import Path
import sys


UPSTREAM_COMMIT = "31cb7e624e4fe95301b1be1d4e809111593d2e45"
OBJECT_ID = 1
PROTOCOL = 1
MAX_MESSAGE = 256 * 1024
CUDA_ALLOCATOR_FRACTION = 0.9


class ModelUnavailable(Exception):
    pass


class NoSegmentation(Exception):
    pass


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
        raise ModelUnavailable(str(error)) from error

    return np, PIL, torch, torchvision, build_sam3_multiplex_video_predictor


def build_model(installation):
    runtime = load_runtime()
    _, _, torch, _, build_predictor = runtime
    torch.cuda.set_per_process_memory_fraction(CUDA_ALLOCATOR_FRACTION)
    torch.manual_seed(0)
    predictor = build_predictor(
        checkpoint_path=installation["checkpoint"],
        use_fa3=False,
        use_rope_real=True,
        compile=False,
        warm_up=False,
        async_loading_frames=False,
    )
    return runtime, predictor


def segment(request, model, runtime, predictor):
    np, pillow, torch, torchvision, _ = runtime
    seed = request["seed"] if request["seed"] is not None else 0
    torch.manual_seed(seed)

    width, height = request["width"], request["height"]
    positives, negatives = request["positive_points"], request["negative_points"]
    points = [[x / width, y / height] for x, y in positives + negatives]
    labels = [1] * len(positives) + [0] * len(negatives)

    session = predictor.handle_request({"type": "start_session", "resource_path": request["image"]})
    session_id = session["session_id"]
    try:
        answer = predictor.handle_request({
            "type": "add_prompt",
            "session_id": session_id,
            "frame_index": 0,
            "points": points,
            "point_labels": labels,
            "obj_id": OBJECT_ID,
            "rel_coordinates": True,
        })
        output = answer["outputs"]
        matches = [] if output is None else np.flatnonzero(output["out_obj_ids"] == OBJECT_ID)
        if len(matches) == 0:
            raise NoSegmentation("SAM 3.1 did not select an object for the supplied points")
        if len(matches) != 1 or answer["frame_index"] != 0:
            raise RuntimeError("SAM 3.1 returned an ambiguous object or frame")
        mask = np.asarray(output["out_binary_masks"][matches[0]])
        if mask.shape != (height, width) or mask.dtype != np.bool_:
            raise RuntimeError("SAM 3.1 returned a mask outside the input raster grid")
        Path(request["output"]).write_bytes((mask.astype(np.uint8) * 255).tobytes())
    finally:
        predictor.handle_request({"type": "close_session", "session_id": session_id})

    image_size = predictor.model.image_size
    return {
        "model": model,
        "coverage": {"format": "coverage-u8", "width": width, "height": height},
        "preprocessing": {
            "input": {"format": "RGB8 PNG", "width": width, "height": height},
            "resize": {"width": image_size, "height": image_size, "filter": "Pillow bilinear"},
            "normalization": {"range": [0, 1], "mean": [0.5] * 3, "std": [0.5] * 3},
            "points": {"coordinates": "x / input width, y / input height", "values": points},
            "output_mapping": {"frame": "input raster", "transform": "identity"},
            "mask_resize": {"filter": "bilinear", "align_corners": False},
        },
        "settings": {
            "execution_class": "cuda-bfloat16",
            "determinism": "not-guaranteed",
            "worker_protocol": PROTOCOL,
            "prompt_session": "fresh",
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
            "cuda_allocator_fraction": CUDA_ALLOCATOR_FRACTION,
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


def serve():
    output = sys.stdout
    runtime = predictor = model = None
    while line := sys.stdin.buffer.readline(MAX_MESSAGE + 1):
        if len(line) > MAX_MESSAGE:
            raise RuntimeError("worker request exceeds its size limit")
        request = json.loads(line)
        if request["protocol"] != PROTOCOL:
            raise RuntimeError("unsupported worker protocol")
        reply = {"protocol": PROTOCOL, "id": request["id"]}
        with contextlib.redirect_stdout(sys.stderr):
            try:
                method = request["method"]
                payload = request["payload"]
                if method == "hello" and predictor is None:
                    model = payload["model"]
                    runtime, predictor = build_model(payload)
                    reply["result"] = {
                        "model": model,
                        "capabilities": ["segment", "fresh-session", "ping"],
                    }
                elif method == "ping" and predictor is not None:
                    reply["result"] = {"status": "ready"}
                elif method == "segment" and predictor is not None:
                    reply["result"] = segment(payload, model, runtime, predictor)
                else:
                    raise RuntimeError("invalid worker request for the current state")
            except ModelUnavailable as error:
                reply.update(error="model_unavailable", message=str(error)[:4000])
            except NoSegmentation as error:
                reply.update(error="no_segmentation", message=str(error)[:4000])
            except Exception as error:
                reply.update(error="inference_failed", message=str(error)[:4000])
        print(json.dumps(reply), file=output, flush=True)


if __name__ == "__main__":
    serve()
