# Point-guided segmentation

## CPU models

Quanta 1.0 qualifies `cpu-point-v2` on the Linux x86-64 reference target. It fits regularized color and local texture distributions to the point neighborhoods, estimates foreground and background proximity along image edges, and combines those signals in a graph cut. The result contains only foreground connected to a positive point. Nearby pairs of positive and negative points reduce the boundary smoothing so a small object can retain its edges.

`cpu-point-v1` remains available with its original color-based algorithm. Both CPU models are built into Quanta and run without Python, GPUs, or external weights. Each inference records the model ID and revision, prior and worker digests, fitted parameters digest, input frame, preprocessing, and packed binary coverage digest. Use `QUANTA_DISABLE_INFERENCE=1` to verify that a saved edit renders from its materialized mask.

Use positive points on different parts of the target and negative points on nearby confusable background. Prompts name pixel centers in a developed sRGB render frame. The model uses local appearance and boundaries, so targets with similar textures or occlusion may require additional points. The evaluation concerns binary foreground coverage. Fine strands and fractional alpha are outside that claim.

```sh
cargo run --locked --release -p quanta-ml --example cpu_point_release
```

The release check preserves the original chart threshold and exercises registered photographic conditions. The 0.0.1 RAW portrait remains a historical workflow with its pinned mask and pixels. Current CLI and MCP tests verify saved CPU coverage, including fresh-process replay after clearing caches and disabling inference.

| Fixture | Model | Minimum IoU | Reference result |
| --- | --- | ---: | ---: |
| Historical orange-ball chart | `cpu-point-v1` | 0.95 | 1.000 |
| Historical orange-ball chart | `cpu-point-v2` | 0.95 | 0.972 |
| Lunar astronaut, low contrast | `cpu-point-v2` | 0.55 | 0.647 |
| Espresso arrangement, similar colors | `cpu-point-v2` | 0.70 | 0.897 |
| Camera operator's hair | `cpu-point-v2` | 0.60 | 0.812 |
| Apollo 8 Earthrise, audited visible-subject label | `cpu-point-v2` | 0.80 | 0.956 |
| Greek coin with a negative point on the neighboring coin | `cpu-point-v2` | 0.72 | 0.889 |
| Lunar bootprint, repeated texture | `cpu-point-v2` | 0.65 | 0.784 |
| Saturn polar vortex, low contrast | `cpu-point-v2` | 0.70 | 0.753 |
| Mars parachute, 30-pixel label | `cpu-point-v2` | 0.55 | 0.581 |
| Apollo 11 Earthrise, held back until the final model was frozen | `cpu-point-v2` | 0.80 | 0.920 |

The neighboring Greek coin received 0% foreground coverage in its registered distractor region, within the 15% limit. The original Apollo 8 Earthrise trace gave 0.775 IoU against the same 0.80 threshold. The runner continues to report that result and saves a difference image. An image-coordinate audit found that the trace included black sky above Earth and omitted visibly illuminated pixels below it. The versioned replacement uses an image-only color rule inside an Earth-only rectangle and excludes the unlit part of the subject and the lunar horizon. [Primary corpus](../../tests/fixtures/segmentation-held-out/manifest.json) · [Annotation audit](../../tests/fixtures/segmentation-held-out/earthrise-visible-v2.json)

Commits `65676e2`, `e5c1922`, and `1417fd6` record the registered sources, labels, prompt budgets, and thresholds before evaluation of their respective sets. The model was frozen at `0ae3b8e` before the final unseen frame. The first `cpu-point-v1` baseline scored 0.039 on the lunar astronaut, 0.768 on espresso, 0.001 on hair, 0.735 against the original Earthrise trace, and 0.001 on the coin. The first V2 iteration missed the Mars threshold at 0.467. The final model's close-prompt smoothing was checked on generated small-object development examples before its independent final evaluation. [Confirmation corpus](../../tests/fixtures/segmentation-confirmation/manifest.json) · [Final confirmation fixture](../../tests/fixtures/segmentation-final/manifest.json)

## Optional Meta SAM 3.1 worker

Quanta runs Meta SAM 3.1 Object Multiplex on one rendered frame using positive and negative points. The worker applies Meta's image loader to a lossless RGB8 PNG of that frame and returns binary coverage on the same grid. Quanta records the frame mapping, checkpoint and worker digests, preprocessing, and inference settings when it materializes coverage. Saved masks can be used without loading SAM again.

### Install the SAM worker runtime

Use Python 3.12, a CUDA GPU with native bfloat16 support, and a driver compatible with CUDA 12.8. The installation below uses Meta's deployment approach and the pinned Quanta source revision. It installs `setuptools` with `pkg_resources`, which the pinned Meta code imports.

```sh
python3.12 -m venv /absolute/path/to/quanta-sam31
/absolute/path/to/quanta-sam31/bin/python -m pip install \
  torch==2.10.0 torchvision==0.25.0 --index-url https://download.pytorch.org/whl/cu128
/absolute/path/to/quanta-sam31/bin/python -m pip install \
  setuptools==80.9.0 einops psutil scipy scikit-image pycocotools \
  'sam3 @ git+https://github.com/facebookresearch/sam3.git@31cb7e624e4fe95301b1be1d4e809111593d2e45'
```

Request access to [Meta's SAM 3.1 checkpoint](https://huggingface.co/facebook/sam3.1) and review the [Meta SAM License](https://github.com/facebookresearch/sam3/blob/31cb7e624e4fe95301b1be1d4e809111593d2e45/LICENSE). Download `sam3.1_multiplex.pt` from the pinned model revision `daa63191845a41281374e725f4c9e51c7a824460` using an approved Hugging Face account. Its published file SHA-256 is `0567debeec80ba4ac6369540c6c248025283cb3ff2b92827509e57e2b3541cb6`. Quanta verifies it before inference. The checkpoint and Meta's code are distributed separately from Quanta.

```sh
export QUANTA_SAM31_PYTHON=/absolute/path/to/quanta-sam31/bin/python
export QUANTA_SAM31_CHECKPOINT=/absolute/path/to/sam3.1_multiplex.pt
cargo run --locked -p quanta-ml --example sam31_release
```

The optional SAM check runs the pinned model on an original labeled chart and compares foreground intersection over union against the fixture's minimum of `0.8`. It fails on missing model dependencies, unexpected fixture or checkpoint bytes, or a mask below the threshold. Both model checks write the actual mask, label mask, and binary difference on below-threshold results. By default the files go under `target/quanta-cpu-point-failure` or `target/quanta-sam31-failure`. Set `QUANTA_SEGMENT_FAILURE_DIR` to choose a destination. The transport tests that exercise disconnections use a deterministic fixture worker.
