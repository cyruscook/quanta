# Scratch U-Net prototype 1 qualification

**F7 remains open.** The genuine CPU graph passed fixed-vector checks, and the detector passed one of nine preregistered photographic gates. Its false proposals overwhelm the review workflow. [Frozen thresholds and gates](../gates.json) · [Per-original measurements](results.json) · [Graph inventory](inventory.json)

| Corpus | Quanta prototype precision | Quanta prototype recall | False proposals per MP | DoG precision | DoG recall | DoG false proposals per MP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Four FILM-AA polygon-labeled scans | 1.72% | 90.12% | 4,173.9 | 0.50% | 50.44% | 8,210.5 |
| Four FILM-R damaged and restored pairs | 10.17% | 39.31% | 289.2 | 3.43% | 74.58% | 1,748.4 |

The authentic blank-frame scans had 5,434 expert labels. The paired photo evaluation had 2,002 approximate components derived from the expert restorations. The two test sets stayed outside threshold selection. The U-Net threshold of 0.35 gave the best development F1 of 0.114. The difference-of-Gaussians baseline used 0.026 and reached F1 0.119 on development. [Original split and rights](../corpus.json)

| Negative | Proposals per MP | Limit |
| --- | ---: | ---: |
| Wires | 383.4 | 5 |
| Eyelashes | 640.9 | 5 |
| Wave crests | 1,215.1 | 5 |
| Fabric | 1,997.1 | 5 |
| Clean restored Ektachrome scan | 121.2 | 5 |

## Pool scan

The U-Net matched 17 of 21 reviewed marks across 3,093 proposals. It missed 12 of 38 reviewed endpoints, or 31.6%, against a limit of 25%. The initial manual trace matched 20 reviewed groups and missed one endpoint under the same scoring approximation. The prototype generated 3,076 unmatched proposals and would require at least four added regions and an estimated 15 coverage extensions. These counts estimate editing work from the frozen marks. Actual agent corrections have yet to be measured. The detector preserved the exact input pixel digest. [Manual trace coordinates](../../agentic-drive/runs/fine-retouch/pool-marks.json)

The crops below describe failures on the 2440 × 1830 display grid. The evaluator writes the full proposal overlay, native coverage runs and their exact graph and frame digests. The coordinates can be loaded directly in the original pool benchmark.

| Crop | Bounds `[left, top, right, bottom]` | Observation |
| --- | --- | --- |
| Cloud loop | `[703, 431, 864, 571]` | The detector found the high-contrast arc and missed much of the faint lower loop tail. |
| Surf | `[2100, 928, 2258, 1068]` | Real crests account for much of the proposed coverage. Detection also broke up the actual scratch. |
| Pool speck | `[1966, 1670, 2000, 1703]` | Explicit acceptance of proposal 2405 removed the dark center. A bright rim remained with the smaller inferred mask. The reviewed manual brush covered the rim more fully. |

The installed Linux x86-64 Quanta 6.5.0 CLI replayed the real proposal through Repair as a separate candidate. Proposal 2405 changed 87 pixels and preserved every pixel outside accepted coverage. The reviewed manual brush changed 145 pixels on the same ungraded frame. The saved head remained unchanged. The v6.5.0 archive SHA-256 was `1fea4a68f157c0449e539acbce6bc52b1d40b529b57de4534d789e993f018738`. [Repair receipt](repair-comparison.json) · [Official release](https://github.com/cyruscook/quanta/releases/tag/v6.5.0)

## Runtime

PyTorch 2.8.0 CPU and ONNX Runtime 1.22.1 CPU agreed on the procedural tile within the frozen tolerance of `1e-5 + 1e-4 × |reference|`. ONNX Runtime Web 1.22.0 WASM had a maximum absolute error of `2.205371856689453e-6` in both Node and Chromium 156.0.8078.79 on Linux. Chromium used one WASM thread, with GPU disabled and cross-origin isolation off. On this contended AMD EPYC 9V74 cloud instance, the local Chromium graph initialized in about 367 ms after receiving the assets and ran a single 128 × 128 tile in about 31 ms. The Python single-thread native result for the 4.47 MP pool frame took 10.21 seconds. These measurements cover the graph and benchmark. Deployed browser integration, real offline pack installation, public MCP dispatch and cross-surface replay still need testing. [Chromium test page](../verify_browser.html) · [Fixed test vector](inventory.json)
