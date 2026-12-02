# Learned repair feasibility gates

Freeze the published controlled jetty, rock and knit scratch geometry and the reviewed pool mark coordinates before running MI-GAN. The comparison uses sRGB code values on the same native grids. Existing Clone, Remove and Repair measurements provide reference points. For the selected shipping model, require masked MAE no more than 1.10× the lowest of the three existing baselines on each controlled scratch. Require gradient RMS within 25% of the clean target. The pool has no clean comparison, so review the cloud loop, right curl, surf and pool speck at native scale. Record failures for holes that do not fit the 256 and 512 windows, and review the wide beam where it fits. Outside-mask preservation is exact. Compare native and fresh browser inference with at most one sRGB code difference after rounding and at most 0.001 model-space float difference over the selected patch.

Use a 24-pixel minimum context border in the frozen geometry. Each window center follows the target bounding box and uses clamped frame edges for RGB padding. The present benchmark uses `0 = fill`, `1 = known` in the model input. A target pixel is hidden from the model whenever its feathered coverage is positive. Feed `[known − 0.5, (2×sRGB − 1) × known]` as one NCHW float32 tensor. The graph produces three channels in the `[-1,1]` display encoding, with overshoots clamped before the display transfer is inverted. The native grid is the observed developed frame after EXIF orientation. The window preserves that orientation and grid scale. A separate linear RGB compositor blends the accepted pixels by the original coverage and strength, preserving frame alpha. Reject windows that cannot retain the required context. An accepted uncompressed patch uses 12 bytes per RGB pixel and another 4 bytes per pixel when the coverage is serialized alongside it. With the fixed 24-pixel context, the largest 256-pixel model target uses 692,224 bytes before store headers. Authoritative persistence still needs the actual upstream-frame binding. Reference execution is single-thread CPU with a 3-second warm limit for the 256-pixel browser repair.

## Weight provenance

Picsart AI Research’s explicit MIT weights grant covers the official Places2 256 and 512 state dictionaries. Distributions must include its copyright and permission notice. The converter binds the source commit, verifies each checkpoint digest, loads its state dictionary strictly and preserves its stored synthesis noise buffers. It exports the inference generator only. [Weight grant](https://github.com/Picsart-AI-Research/MI-GAN/blob/2b793c5ece43f4253e32d4afc257120a5deed6f5/LICENSE-WEIGHTS) · [256 checkpoint](https://drive.google.com/file/d/1rEJ8uJszUOkP95hcq4Bbr-4M-dlyDeMa/view) · [512 checkpoint](https://drive.google.com/file/d/1D_YCuCgo20S2256sqpedsmENNm2WMtVY/view) · [Converter](convert_migan.py)

| Model | Checkpoint bytes and SHA-256 | Opset-17 ONNX bytes and SHA-256 |
| --- | --- | --- |
| Places2 256 | 25,231,129 · `8b82b2e82fc8e5a2e1f06827594aac1a5d66a9ca41e24199ddd969847788097f` | 24,743,660 · `3cd5bb0789b1026c3ba94bc437aa8941283f2289767ff4e50c19477c45b61474` |
| Places2 512 | 29,553,256 · `1d6087eee0aac8923ad2606be5d8caeb4824d3e4de331995e420c74e124a466a` | 28,026,401 · `feb45830c46052d80c0013fdc5f36174a7ade06edba274c0ede7e6735397fb02` |

The upstream-linked 512 pipeline graph has SHA-256 `6f1f3530a1a2324b19752018ce756088b07973cda8d7d890034ace5c8a48c40b`. It accepts uint8 RGB and binary known coverage. It embeds a resizer and its own blending policy. Quanta’s experimental graph keeps the preprocessing and compositor under renderer control for native-scale, fractional mask and alpha semantics. [Upstream pipeline](https://huggingface.co/andraniksargsyan/migan/blob/1538c135034b8cfe7a8472f34d09c8a5a45b17a7/migan_pipeline_v2.onnx)

## Results

| Target | Best prior method and MAE | MI-GAN 256 MAE | MI-GAN 512 MAE |
| --- | --- | --- | --- |
| Jetty scratch | Repair 5.01 | 4.86 | 5.05 |
| Rock scratch | Repair 37.67 | 27.58 | 28.66 |
| Knit scratch | Remove 7.19 | 10.59 | 9.79 |
| 56 × 430 beam | Remove 9.55 | Window too small | 10.10 |
| 78 × 800 zipper | Remove 8.38 | Window too small | Window too small |

Every native candidate preserved all RGB bytes at zero coverage. The renderer vectors also exercise feathering, partial alpha, transparent hidden-color preservation, and validation before writing. Both model sizes failed the knit MAE gate. The 512 model also fell below the gradient RMS lower bound on jetty and rock. The 256 model remains the better starting point for thin native-scale scratches. [Controlled measurements](results/controlled.json) · [Knit](results/knit_scratch.png)

Chromium 156 ran both exact graphs with ONNX Runtime Web WASM 1.24.3, `numThreads=1`, and GPU disabled. On the jetty scratch the maximum masked difference against native ONNX Runtime 1.24.4 was `5.365e-7`, with identical rounded channel codes. The first warm 256-pixel run took 8.17 seconds on the shared AMD EPYC 9V74 host. An isolated 256 follow-up completed in 2.50 seconds. Timings varied with the shared host load. The worker fetched only its locally routed assets. [First Chromium run](results/chromium.json) · [Isolated 256 rerun](results/chromium-256-repeat.json)

## Reproduce

Use Python 3.12, `torch==2.10.0+cpu`, `onnx==1.20.1`, `onnxruntime==1.24.4`, `numpy==2.3.5` and `pillow==13.0.0`. Install `onnxruntime-web@1.24.3` and `playwright-core@1.58.2` into the directory passed to the browser runner. Preserve native resolution when inspecting the generated sheets. The pool comparison uses the ungraded scan, the prior reviewed marks and same-grid results from Clone, Remove and Repair. The controlled targets use the published baseline’s source pixels, geometry and scores. [Retouch benchmark](../agentic-drive/runs/fine-retouch/README.md)

```sh
python benchmarks/repair/convert_migan.py /tmp/MI-GAN migan_256_places2.pt 256 /tmp/migan256.onnx
python benchmarks/repair/convert_migan.py /tmp/MI-GAN migan_512_places2.pt 512 /tmp/migan512.onnx
python benchmarks/repair/learned_review.py target/release/quanta /tmp/migan256.onnx /tmp/migan512.onnx /tmp/migan-review
node benchmarks/repair/browser-graph-review.mjs /tmp/ort-deps /tmp/migan-review/vectors /tmp/migan-web.json /usr/bin/chromium
```

The application still needs model-pack installation, immutable artifact integration, public CLI/MCP/browser calls and portable replay. Rigorous consumer-device timing, browser memory limits and controlled visual review remain release gates.

## Pool and proposal results

MI-GAN removed the reviewed pool speck and right curl. The cloud loop retains weaker peripheral marks where coverage ends. The surf strand is filled where the brush covers it, with softer foam texture than the scan. The 512 window brought no clear improvement across these four crops. All eight candidate renders preserve every source byte outside their targets. Warm native 256 varied from 0.82–5.35 seconds on the shared host. The two native sessions coexist in this bench and peaked at 1.73 GiB RSS. A separate combined Chromium run measured a 614 MiB renderer process peak RSS. Both figures include other process allocations and leave WASM linear memory and the full viewer’s 1.5 GiB PSS gate open. [Native pool measurements](results/pool.json) · [Browser memory measurements](results/chromium-memory.json)

A separate check loaded the authors’ original PyTorch code and state dictionaries on the frozen fixtures. Maximum absolute Torch-to-ONNX differences were `6.56e-7` for MI-GAN 256, `2.56e-6` for MI-GAN 512, and `5.37e-7` for FFDNet-color. In the browser harness, flipping a graph byte while retaining its expected digest produced a `Graph digest mismatch` before inference. [Checkpoint reference](results/checkpoint-reference.json) · [Corrupt graph result](results/corrupt-graph.json)

The scratch detector’s explicitly selected proposals 2405 and 684 also ran through MI-GAN 256. The benchmark checks the source and observation-grid digests before accepting proposal runs. In-bounds target changes were 87/87 and 194/195 pixels. The surf result still shows scratch sections omitted by the detector. The Chromium worker ran both accepted inputs, with exact rounded codes against native CPU and warm 256-pixel results of 1.23–1.46 seconds in this run. [Proposal compositor](learned_proposal_review.py) · [Native measurements](results/scratch-proposals.json) · [Chromium measurements](results/scratch-proposals-chromium.json)

## Smaller repair candidate

An exploratory QOperator conversion with per-channel INT8 weights and generated calibration contexts reduced the graph to 7,029,435 bytes, SHA-256 `59a41564e1e93d0050c55be8c7cd17c28ddb7f44a74a0484298fea0465ea12b8`. The warm single-thread Chromium result took 3.45 seconds initially and 2.74 seconds in its isolated follow-up. Native and browser model outputs matched exactly on the jetty fixture. The variant improved the measured rock repair to 25.66 MAE, but worsened jetty to 6.01 and knit to 11.92, both above the frozen quality thresholds. Reproduce with `scipy==1.17.1` and the calibration script. [Calibration script](quantize_migan.py) · [Native timing](results/quant-native.json) · [First Chromium timing](results/quant-web.json) · [Isolated rerun](results/quant-web-repeat.json) · [Quality measurements](results/quant-quality.json)

## Context and rotation comparison

Averaging four orientation-corrected runs brought knit MAE to 8.96, above the frozen 7.91 limit. It reduced rock MAE to 23.65 while retaining just 71.6% of clean gradient RMS. Using narrower 144-, 160- and 192-pixel contexts with bilinear RGB resampling and nearest-neighbor coverage raised knit MAE to 29.99, 27.27 and 22.96 respectively. Each narrowed context also fell below the rock gradient gate. The native-scale 256 result remains the stronger single-pass candidate. [Comparison](results/context-comparison.json) · [Reproduction script](compare_context.py)

## Retained patch replay

The versioned project catalog can retain lossless working-linear RGB and coverage in a source-grid rectangle. The patch binds the source interpretation and ordered upstream working operations. Removing or altering an upstream operation invalidates the patch and asks for regeneration. Changing the patch strength and applying later geometry preserve the binding. The project limits patch payloads to 32 MiB and verifies the patch digest before rendering. Accepted candidate metadata and bytes publish together at the project root.

The retained-operation path is exercised with an independent patch vector on an oriented JPEG. The model runs above remain experiments. Public learned candidate generation requires a qualified model and verified install contract.

The replay smoke test uses the CLI and MCP binaries and a built viewer. It generates a temporary self-contained project from the Rust test, opens it in a fresh browser, edits strength offline, checks stale-input rejection, compares a PNG export, and reopens the downloaded archive natively.

```sh
fixture=$(mktemp -d)/repair-fixture.quanta
QUANTA_TEST_REPAIR_PROJECT="$fixture" cargo test --locked -p quanta-service --test portable retained_repair
cargo build --locked -p quanta-cli -p quanta-mcp
scripts/build-viewer
node tests/viewer/retained-repair.mjs dist/viewer target/debug/quanta "$fixture"
```
