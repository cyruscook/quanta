# SlimSAM-77-uniform qualification candidate

Use the two published ONNX graphs verbatim, with the manifest's digests and
immutable URLs. [Manifest](manifest.json)

The original SlimSAM-77 checkpoint has SHA-256
`986566e0607a2875291cf2e3a6a29309964f33d6bbdb526ed072aec055e24d09`.
The Hugging Face conversion has SHA-256
`b0ee221e3d33935807a820c157fec81a537b3b9979edc88b148a8dae8bbdd5d2`.
[Original checkpoint](https://huggingface.co/Zigeng/SlimSAM/tree/85550865f2bd43f7bbba71fff2c0ac2eb46982d9) ·
[Hugging Face conversion](https://huggingface.co/nielsr/slimsam-77-uniform/tree/72a5ae6ca4d1da579a001f6f008b6fb949282c10) ·
[Quantization configuration](https://huggingface.co/Xenova/slimsam-77-uniform/blob/5850ab45f587c112167512ffef949107115e26a0/quantize_config.json)

## Reproduce

Copy the two verified graph files into a local asset directory. Use Python 3.12
with NumPy 2.2.6, Pillow 12.0.0, and ONNX Runtime 1.23.2. The optional CPU mask
dump enables direct comparison on the same labels and click sets.

```sh
export QUANTA_SEGMENT_COMPARISON_DIR=/tmp/quanta-cpu-v2-masks
cargo run --locked --release -p quanta-ml --example cpu_point_release
python packaging/model-packs/slimsam-77-uniform/qualify.py "$ASSET_DIR" \
  --cpu-masks "$QUANTA_SEGMENT_COMPARISON_DIR"
python packaging/model-packs/slimsam-77-uniform/qualify.py "$ASSET_DIR" \
  --case lunar-astronaut --vectors "$VECTOR_DIR"
```

For the WASM probe, copy `qualify-wasm.mjs` and `manifest.json` to a disposable
directory and install `onnxruntime-web@1.23.2` there. Use Node 24 to run
`node qualify-wasm.mjs "$ASSET_DIR" "$VECTOR_DIR"`. The resulting raw logit
comparison covers all three candidate masks. The executable uses the same
WASM provider as the browser and emits process RSS.

## Observed results

The existing CPU release example passed all required IoU and distractor gates.
For lunar astronaut, CPU V2 scored **0.481** IoU and **0.129** boundary F at
two pixels after one click, and **0.647** IoU and **0.295** boundary F after the
10 registered corrections. SlimSAM scored **0.103 / 0.000** after one click and
**0.835 / 0.541** after the same corrections. For the repeated-texture lunar
bootprint, SlimSAM improved from **0.062** to **0.820** IoU after eight
registered corrections. On the 30-pixel Mars parachute label it improved from
**0.609** to **0.636** after four registered corrections.

On a shared Linux x86-64 runner, the lunar astronaut encoder took **11.8 s**
in a later lower-contention native run and **26.2 s** in the initial run.
The later native decode took **279 ms** for the first prompt and **232 ms**
for the corrected prompt. The single-thread WASM probe took **5.3 s** to
initialize the sessions, **114.4 s** to encode and **2.38 s** to decode under
contention. Process RSS after encoding was **2.05 GB**. The fraction of raw
mask logits whose sign differed between native CPU and WASM was **0.2945%**.
These figures exceed the handoff's latency target. A deployed-browser memory
measurement remains pending.

An Apache-licensed OpenCV EfficientSAM-Ti INT8 alternative was also tried
with the ONNX model split at the encoder output for cached repeat prompts.
The first fixture scored **0.063** IoU after one click and **0.237** after
the graph's limit of six clicks, below the **0.55** lunar astronaut benchmark.
Encoding took **27.5 s** under contention. The evaluated artifact was
`image_segmentation_efficientsam_ti_2025april_int8.onnx`, SHA-256
`5ecc8d59a2802c32246e68553e1cf8ce74cf74ba707b84f206eb9181ff774b4e`.
EdgeSAM-3× is under a noncommercial license from its authors and was excluded
from the general release candidate pool.
[EfficientSAM-Ti source](https://huggingface.co/opencv/image_segmentation_efficientsam/tree/1e791988b34b2098736003057da0f3e6bc826259) ·
[EdgeSAM license](https://github.com/chongzhou96/EdgeSAM/blob/master/LICENSE)

A lower-resolution DINOv2-small UINT8 experiment computed a `16 × 16` patch
embedding from the developed frame. It compared cosine similarity with the
click embeddings, refined the resulting field with a guided RGB filter, and
retained foreground connected to a positive click. On Linux CPU, the encoder
took **291–510 ms** on the sampled fixtures and corrected prompts took
**16–45 ms**. The lunar bootprint scored **0.708** IoU on one click and
**0.817** after corrections. Corrected IoU fell to **0.003** on Saturn's vortex
and **0.033** on the Mars parachute, so the candidate missed the small-object
and low-contrast gates. The downloaded graph's SHA-256 was
`6d10d812e13012b8a0c9f29c04db0b06d6704270649cea734443ed0a9c764312`.
[Original Apache-2.0 model](https://huggingface.co/facebook/dinov2-small/tree/ed25f3a31f01632728cabb09d1542f84ab7b0056) ·
[ONNX graph](https://huggingface.co/Xenova/dinov2-small/blob/c2bb04a51fab207c420665f1946016107bffc701/onnx/model_uint8.onnx)
