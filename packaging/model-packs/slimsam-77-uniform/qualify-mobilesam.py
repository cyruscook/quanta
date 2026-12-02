"""Evaluate the pinned quantized MobileSAM proposal on the learned-selection fixtures."""

import argparse
from pathlib import Path
import json

import numpy as np
import onnxruntime as ort
from PIL import Image

from qualify import scores, timed, verified_bytes


ENCODER_SOURCE_SHA = "580f5fb648ea1062c0aabc26217aed56921985f03f0cbbd852bba81d760cc749"
ENCODER_SHA = "09119f9bbaa7860566258ec3076efe704220cdf2314c86767287ba4e9b5dd0d3"
DECODER_SHA = "8976b90a87ba50a6a72217a5ff994f7d25ce16f2229fcc1ed259e1294c622ffe"


def predict(decoder, embedding, rgb, resized, positive, negative):
    points = np.array(positive + negative + [[0., 0.]], dtype=np.float32)
    points *= np.array([resized[0] / rgb.width, resized[1] / rgb.height], dtype=np.float32)
    feeds = {
        "image_embeddings": embedding,
        "point_coords": points[None],
        "point_labels": np.array([1] * len(positive) + [0] * len(negative) + [-1], np.float32)[None],
        "mask_input": np.zeros((1, 1, 256, 256), np.float32),
        "has_mask_input": np.zeros(1, np.float32),
        "orig_im_size": np.array([rgb.height, rgb.width], np.float32),
    }
    (logits, confidence, _), elapsed = timed(lambda: decoder.run(None, feeds))
    masks = logits[0] > 0
    agrees = [
        index for index, mask in enumerate(masks)
        if all(mask[int(y), int(x)] for x, y in positive)
        and not any(mask[int(y), int(x)] for x, y in negative)
    ]
    rank = agrees or range(len(masks))
    selected = max(rank, key=lambda index: confidence[0, index])
    return masks[selected], elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("encoder", type=Path)
    parser.add_argument("decoder", type=Path)
    parser.add_argument("--quantize-from", type=Path)
    parser.add_argument("--case")
    args = parser.parse_args()
    if ort.__version__ != "1.23.2":
        raise ValueError("Expected ONNX Runtime 1.23.2")
    if args.quantize_from:
        from onnxruntime.quantization import QuantType, quantize_dynamic
        verified_bytes(args.quantize_from, ENCODER_SOURCE_SHA)
        quantize_dynamic(
            args.quantize_from, args.encoder, op_types_to_quantize=["MatMul"],
            weight_type=QuantType.QInt8, per_channel=True, reduce_range=True,
        )
    options = ort.SessionOptions()
    options.intra_op_num_threads = 1
    options.inter_op_num_threads = 1
    encoder = ort.InferenceSession(
        verified_bytes(args.encoder, ENCODER_SHA), sess_options=options, providers=["CPUExecutionProvider"]
    )
    decoder = ort.InferenceSession(
        verified_bytes(args.decoder, DECODER_SHA), sess_options=options, providers=["CPUExecutionProvider"]
    )
    fixtures = Path(__file__).resolve().parents[3] / "tests/fixtures/segmentation-learned-confirmation"
    cases = json.loads((fixtures / "manifest.json").read_text())["cases"]
    for case in cases:
        if args.case and case["id"] != args.case:
            continue
        verified_bytes(fixtures / case["input"], case["input_sha256"])
        verified_bytes(fixtures / case["reference"], case["reference_sha256"])
        rgb = Image.open(fixtures / case["input"]).convert("RGB")
        reference = np.asarray(Image.open(fixtures / case["reference"])) >= 128
        resized = tuple(int(dimension * 1024 / max(rgb.size) + 0.5) for dimension in rgb.size)
        pixels = np.asarray(rgb.resize(resized, Image.Resampling.BILINEAR), np.float32)
        (embedding,), encoder_ms = timed(lambda: encoder.run(None, {"input_image": pixels}))
        for mode in ("first", "corrected"):
            positive = case["positive_points"][:1] if mode == "first" else case["positive_points"]
            negative = [] if mode == "first" else case["negative_points"]
            mask, decoder_ms = predict(decoder, embedding, rgb, resized, positive, negative)
            iou, boundary = scores(mask, reference)
            print(json.dumps({
                "case": case["id"], "mode": mode, "clicks": len(positive) + len(negative),
                "encoder_ms": encoder_ms if mode == "first" else None,
                "decoder_ms": decoder_ms, "iou": iou, "boundary_f_2_px": boundary,
            }), flush=True)


if __name__ == "__main__":
    main()
