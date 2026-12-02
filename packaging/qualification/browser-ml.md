# Browser and native ML qualification

The integration baseline is v6.5.0, main commit `1a02dda72748df8594ea00b15daba756f1675418`, project format 3, renderer 2.0.0 and command contract v3. Main, the latest published tag, and the live Pages stamp agreed on 2 December 2026. GitHub reported no open issues or PRs at the start. The source, Linux x86-64, macOS arm64 and viewer downloads each had a checksum sidecar. The latest baseline tag check and Pages deployment passed. [Tag checks](https://github.com/cyruscook/quanta/actions/runs/46831945821) · [Deployment](https://github.com/cyruscook/quanta/actions/runs/46835412589) · [Release inventory](https://github.com/cyruscook/quanta/releases/tag/v6.5.0)

The local baseline run passed its compiled tests. Its documentation phase overlapped an integration checkout change and was rerun successfully in a detached v6.5.0 worktree. The sorted tracked fixture and benchmark file inventory at baseline can be reproduced with `git ls-files tests/fixtures benchmarks -z | xargs -0 sha256sum`. Its SHA-256 is `c7556801aa6ec7cb808c3f0b41d99a26b98e8694d1a482969eb6258fd292d590`.

| Milestone | Owner | Dependency | Tested input | Tests and evidence | Open gate |
| --- | --- | --- | --- | --- | --- |
| M0 baseline | Release owner | Main | v6.5.0 | [CPU and browser reference budgets](README.md), [frozen grade/depth/style thresholds](../../benchmarks/grade-depth-style/gates.json), [scratch thresholds](../../benchmarks/scratch/gates.json) | Consumer PC performance evidence |
| M1 portable editing | Portable commands, browser, selection | Baseline | [PR 21](https://github.com/cyruscook/quanta/pull/21) | [Real browser controls, CLI/MCP round trips, quota and conflicts](../../tests/viewer/authoring.mjs) | Repeat on integrated candidate and verify writable-directory recovery |
| M2 installed graph | Inference, grade, browser | M1 | Adaptive grade revision 1, graph SHA-256 `33ffde405b9eba686a74bacc6b7113192fcd3fa7a67f54802b42befcca729b9f` | [Offline browser install, corrupt-weight recovery and no-model replay](../../tests/viewer/model-grade.mjs), [CLI and MCP grade and export](../../benchmarks/grade-depth-style/native_grade_transport.py) | Packaged and hosted qualification |
| M3 feature matrix | Feature owners below | M1, M2 | Candidate packs below | Local tests and evaluation reports below | Photographic, command-surface and source-format rows remain open |
| M4 release candidate | Release owner | M3 | Development branches only | [Hosted qualification history](https://github.com/cyruscook/quanta/actions/workflows/check.yml?query=branch%3Aqualification%2Fbrowser-ml) | Freeze a candidate after M3 |
| M5 public distribution | Release owner | M4 | Latest public release v6.5.0 | [Distribution procedure](../DISTRIBUTION.md) | New verified tag, downloads, deployed and offline round trip |

## Capabilities

“Graph” records an inference engine result. “Command” records work through a product surface. A command result here still needs release qualification.

| Feature and owner | CLI | Stdio MCP | Browser | Evidence and remaining gate |
| --- | --- | --- | --- | --- |
| F1 point selection · Inference | CPU V2 command | CPU V2 command | CPU V2 command | [Fixture results and learned selector trials](../model-packs/slimsam-77-uniform/README.md). Learned candidates missed latency or selection thresholds. |
| F2 portraits · Inference | CPU graphs | Pending | CPU graphs | [Portrait trials](../model-packs/mediapipe-portrait/README.md). Independent labels and full group-revision edits remain open. |
| F3 grade · Color | Command | Command | Command | [Adaptive grade](../../benchmarks/grade-depth-style/README.md). Protected pixels and zero strength exact in native test. Browser model-disabled round trip passed locally. Full release performance remains open. |
| F4 repair · Restoration | CPU graph | Pending | CPU graph | [MI-GAN trials](../../benchmarks/repair/learned-qualification.md). Both resolutions miss the controlled knit threshold. |
| F5 denoise · Restoration | CPU graph | Pending | CPU graph | [Denoiser trials](../../benchmarks/detail/learned-qualification.md). FFDNet weight terms and real high-ISO quality remain unresolved. The independently trained model missed the PSNR gate. |
| F6 depth · Color | CPU graphs | Pending | CPU graphs | [Depth trials](../../benchmarks/grade-depth-style/README.md). The candidates miss foreground ordering or cross-engine tolerance. |
| F7 defects · Scratch | CPU graph | Pending | CPU graph | [Held-out scan evaluation](../../benchmarks/scratch/candidate/qualification.md). First candidate passed one of nine gates. |
| F8 reference style · Color | CPU graphs | Pending | CPU graphs | [Style trials](../../benchmarks/grade-depth-style/README.md). Portable authoring and bounded full-resolution export remain open. |

GitHub-hosted Windows and Apple Silicon runners are available for qualification. The platform reports record actual CPU, browser and memory. The 8 GB consumer Windows laptop is a separate, unmeasured reference profile.
