# Adaptive grade model pack

This pack uses the paired sRGB Image-Adaptive-3DLUT classifier and three basis tables by Hui Zeng and collaborators. They are included in the pinned upstream Apache-2.0 repository. Quanta converts the two checkpoints into an ONNX graph with a single thumbnail input and a fused LUT output. The conversion and all pack assets are pinned by digest. [Source repository](https://github.com/HuiZeng/Image-Adaptive-3DLUT/tree/b491f6df64a588864739a157db271e5c848e1805) · [Manifest](manifest.json) · [License](LICENSE)

## Native installation

Obtain or reproduce `grade.onnx` using the feasibility converter. Place the verified asset at `$QUANTA_MODEL_PACKS_DIR/quanta-adaptive-grade/1/grade.onnx`. Point `QUANTA_ONNXRUNTIME_LIBRARY` at a local ONNX Runtime 1.23.x shared library for the host. Quanta uses the CPU Execution Provider with one inference thread. `describe.model_packs` reports the installed file and digest state. [Conversion and verification](../../../benchmarks/grade-depth-style/README.md)

Run `grade` through the CLI or `quanta_grade` through the stdio server with the developed display-referred source revision and a new node ID. New suggestions start at strength 0.45. The response identifies a candidate revision and the inference receipt. Compare it against the base, adjust strength or mask with `apply`, and select the desired candidate using `save`. [Photographic review](../../../benchmarks/grade-depth-style/photographic-review/README.md)

The project retains the predicted LUT as a 431,244-byte content-addressed object. Backup, portable project export and later rendering carry the LUT with the revision. The pack and runtime can be removed after acceptance. To test replay with inference disabled, set `QUANTA_DISABLE_INFERENCE=1` and render, edit or export the accepted revision. Each project can retain up to 128 distinct grade LUTs.
