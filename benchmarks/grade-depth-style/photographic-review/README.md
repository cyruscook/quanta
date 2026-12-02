# Adaptive grade photographic review

Seven independently selected developed photographs cover three complexions, bright shuttle surfaces and clouds, a blue and cyan landscape, saturated plumage, and deep feather shadows. The originals and manual forehead sample boxes are pinned by [source and SHA-256](sources.json). The review used the packaged ONNX graph through native `grade`. Each photograph produced its own retained LUT. Full-resolution PNG exports at baseline, 0.30, 0.45, 0.65 and 1.00 used the same LUT per scene and ran with inference disabled.

## Decision

Use **0.45** for new suggestions. It gives the grade enough effect to evaluate in an aligned comparison and reduces the prior 0.65 setting's skin lightening and changes to saturated areas. The two comparison steps in discovery start at 0.45 and 0.225. The dialog still offers the full range. The candidate requires an explicit save.

The three forehead samples moved by a median ΔE76 of 4.04–7.62 at 0.45 and 5.74–10.58 at 0.65, a reduction of 28–30%. Williams's forehead is markedly yellower at 0.65. Koch's skin is substantially lighter at 0.65, while Watkins's face has a milder lift with cooler forehead samples. At 0.45, Williams's skin remains noticeably warmer and Koch's skin visibly brighter. Photograph-specific adjustments remain useful before saving.

## Measurement

Reported ΔE76 is Euclidean distance in D65 CIELAB from the baseline export. A neutral sample has initial chroma at most 8 and L* from 20 through 90. A saturated sample has initial chroma at least 45. A newly clipped channel reaches 255 from an initial code at most 250, or reaches 0 from a code at least 5. Clip percentages count affected image pixels across all three channels. These measurements describe changes to the displayed photograph. The seven scenes and single visual reviewer yield a starting strength for review, with no reference grade or preference panel.

## Offline replay

A project created with the old command's omitted strength saved an adaptive-grade node with explicit strength 0.65. The old CLI and updated CLI and MCP server reproduced the same pixel digest with inference disabled and both model environment paths removed. An explicit 0.65 recovered the old idempotent candidate. The updated CLI produced the same revision when strength was omitted and explicitly set to 0.45. The version 1 operation still uses 0.65 when inserted directly without a strength. The command writes its explicit strength into all new adaptive-grade nodes.

## Reproduce

Use the neighboring benchmark requirements, a native CLI and the verified grade pack installed with a local ONNX Runtime library. The runner writes review images, portable projects, a contact sheet and measured values to a new output directory.

```sh
OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 python benchmarks/grade-depth-style/photographic-review/run.py \
  target/release/quanta /tmp/quanta-grade-originals /tmp/quanta-grade-review
```
