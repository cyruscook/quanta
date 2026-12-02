# Browser and native ML qualification

The integration baseline is v6.5.0, main commit `1a02dda72748df8594ea00b15daba756f1675418`, project format 3, renderer 2.0.0 and command contract v3. Main, the latest published tag, and the live Pages stamp agreed on 2 December 2026. GitHub reported no open issues or PRs at the start. The source, Linux x86-64, macOS arm64 and viewer downloads each had a checksum sidecar. The latest baseline tag check and Pages deployment passed. [Tag checks](https://github.com/cyruscook/quanta/actions/runs/46831945821) · [Deployment](https://github.com/cyruscook/quanta/actions/runs/46835412589) · [Release inventory](https://github.com/cyruscook/quanta/releases/tag/v6.5.0)

The local baseline run passed its compiled tests. Its documentation phase overlapped an integration checkout change and was rerun successfully in a detached v6.5.0 worktree. The sorted tracked fixture and benchmark file inventory at baseline can be reproduced with `git ls-files tests/fixtures benchmarks -z | xargs -0 sha256sum`. Its SHA-256 is `c7556801aa6ec7cb808c3f0b41d99a26b98e8694d1a482969eb6258fd292d590`.

| Milestone | Owner | Dependency | Tested input | Tests and evidence | Open gate |
| --- | --- | --- | --- | --- | --- |
| M0 baseline | Release owner | Main | v6.5.0 | [CPU and browser reference budgets](README.md), [frozen grade/depth/style thresholds](../../benchmarks/grade-depth-style/gates.json), [scratch thresholds](../../benchmarks/scratch/gates.json) | Consumer PC performance evidence |
| M1 portable editing | Portable commands, browser, selection | Baseline | [PR 21](https://github.com/cyruscook/quanta/pull/21) | [Real browser controls, CLI/MCP round trips, quota and conflicts](../../tests/viewer/authoring.mjs) | Repeat on frozen integrated build. Chromium granted-directory export, denied access, cancellation and root-last recovery have local tests. |
| M2 installed graph | Inference, grade, browser | M1 | Adaptive grade revision 1, graph SHA-256 `33ffde405b9eba686a74bacc6b7113192fcd3fa7a67f54802b42befcca729b9f` | [Offline browser install, corrupt-weight recovery and no-model replay](../../tests/viewer/model-grade.mjs), [CLI and MCP grade and export](../../benchmarks/grade-depth-style/native_grade_transport.py) | Fresh draft-download verification awaits a qualified release commit. |
| M3 feature matrix | Feature owners below | M1, M2 | Candidate packs below | Local tests and evaluation reports below | Photographic, command-surface and source-format rows remain open |
| M4 release candidate | Release owner | M3 | Development branches only | [Hosted qualification history](https://github.com/cyruscook/quanta/actions/workflows/check.yml?query=branch%3Aqualification%2Fbrowser-ml) | Freeze a candidate after M3 |
| M5 public distribution | Release owner | M4 | Latest public release v6.5.0 | [Distribution procedure](../DISTRIBUTION.md) | New verified tag, downloads, deployed and offline round trip |

## Capabilities

Command results below come from development builds. Release qualification requires the same checks against one tagged distribution.

| Feature and owner | CLI | Stdio MCP | Browser | Evidence and remaining gate |
| --- | --- | --- | --- | --- |
| F1 point selection · Inference | CPU V2 command | CPU V2 command | CPU V2 command | [Independent learned selector trials](../model-packs/slimsam-77-uniform/README.md). MobileSAM improved corrected IoU on eight held-out photos. Its first occluded-wheel mask and 4.66 s WASM encoding missed the gates. |
| F2 portraits · Inference | Command | Command | Command | [Portrait trials](../model-packs/mediapipe-portrait/README.md). Revision 3 supports group face selection and retained named masks. Person IoU 0.797 and hair IoU 0.755. The full independently labeled pose, lighting and occlusion matrix remains open. |
| F3 grade · Color | Command | Command | Command | [Adaptive grade](../../benchmarks/grade-depth-style/README.md). Three branches, protected pixels, editable strength and model-disabled replay tested. |
| F4 repair · Restoration | Command | Command | Command | [Hybrid controlled and real scan tests](../../benchmarks/repair/hybrid-qualification.md). MI-GAN generated the jetty and rock repairs. Periodic sampling passed the knit gate. Outside the target, all image bytes matched. Warm optimized Chromium MI-GAN took 5.10 s against a 3 s target. |
| F5 denoise · Restoration | Command | Command | Command | [FFDNet and high-ISO evaluation](../../benchmarks/detail/learned-qualification.md). MIT checkpoint, tiled output, retained replay and strength edits tested. The current command is limited to developed display-referred photographs up to 1024 px per axis. RAW-in-place replay and camera-size output remain open. |
| F6 depth · Depth | Experimental command | Experimental command | Experimental command | [Depth qualification](../../benchmarks/depth/README.md). Stored-map edits and offline replay pass. The full-float candidate scored 0.05057 on the astronaut ordering gate (minimum 0.10) and passed two of five near-range checks. It took 13.89 s on first Chromium command. |
| F7 defects · Scratch | Benchmark only | Pending | Benchmark only | [Reranker on fresh scans](../../benchmarks/scratch/reranker/README.md), [supervised model on development originals](../../benchmarks/scratch/supervised/README.md). Reranking yielded 2.63% recall on fresh paired photographs. At the false-proposal budget, the third model matched zero labeled defects on both development corpora. All reserved annotated groups have already been scored. |
| F8 reference style · Color | Command | Command | Command | [Style authoring, preview and replay](../../benchmarks/grade-depth-style/README.md). Two references, exact retained tiles and model-free replay passed. On 1024 × 998 pixels Chromium took 5.386 s for the 16-tile candidate and reached 1.32 GiB PSS. Larger full-resolution exports and independent photographic review remain open. |

## Inputs, hardware and distribution

Browser authoring has a 128 MiB encoded-source limit, 24 MP active image limit and 4 MP preview limit. Development tests covered original TIFF, Bayer DNG, linear DNG, CR2, uncompressed X30 RAF and lossless X-T20 RAF. On shared Linux, X30 exported an exact 4000 × 3000 16-bit TIFF. X-T20 exported an exact 6000 × 4000 PNG. Cold fits ranged from 28 to 93 seconds across these two RAFs. The X-T4 lossy test input exceeds the 24 MP limit. [Camera test harness](../../tests/viewer/camera-formats.mjs)

GitHub-hosted Safari 27.2 on an Apple M1 virtual machine completed a real offline grade in 1.06 s in the hosted authoring test. The same run caught CRLF manifest conversion on Windows. The correction pins the manifest checkout bytes across operating systems. The 8 GB consumer Windows laptop is a separate, unmeasured reference profile. [Hosted results](https://github.com/cyruscook/quanta/actions/runs/46849681236)

The offline distribution inventory contains five digest-verified model packs. Each pack archive carries its immutable graph inputs, manifest and notices. The source and native products remain subject to clean-install and release checks after the photographic gates pass. [Pack inventory](../model-packs/distribution.json)
