# Reference CPU qualification

The baseline was measured before the 1.0 renderer changes with the 0.0.1 release-profile CLI on Linux x86-64, an AMD EPYC 9V45, four allocated CPU cores and 16 GiB RAM. Each request launches a fresh CLI process. The full-size 14-bit CR2 is the verified 25 MB Canon EOS 7D corpus member. The long recipe applies 32 masked adjustments to the 256 × 320 reference DNG.

`scripts/benchmark --binary target/release/quanta --raw-cache "$QUANTA_RAW_CACHE" --budgets packaging/qualification/budgets.json` reports end-to-end wall time, peak resident memory from Linux wait4, and the maximum observed increase in bytes under the temporary document and destination (sampled at 10 ms). The clock includes process startup. Filesystem caches are warm across requests. Sampling gives a lower bound for very brief temporary files. Record the machine and its resource limits alongside results.

The per-request budgets were set from the recorded baseline before evaluating 1.0. Time permits 3× the baseline rounded up to seconds, with a one-second floor. Memory permits 1.6× rounded up to 16 MiB with a 64 MiB floor. Additional disk permits 1.6× rounded up to MiB with a 2 MiB floor. These are acceptance ceilings for the specified reference setup. Performance elsewhere depends on the host.

## Release qualification matrix

The optimized acceptance command is `scripts/check-release`. It fetches checksum-pinned camera files. Small original or third-party fixtures, author credits and license references travel with the source. The CPU matrix and recovery cases run without model downloads.

| Owner | Capability | Evidence and acceptance |
| --- | --- | --- |
| Core and store | Historical replay, identity, branches and migration | Archived portrait documents from Quanta 0.0.1, Quanta 1.0.1 and prior `main`. Verify full, region and branch SHA-256 across both transports. The 0.0.1 case requires the released renderer. Compare historical and migrated pixels before saving. The `2.0.0` renderer's portrait fixture checks saved recipe, mask and pixel digests as well as exact region bytes. [Historical fixtures](../../tests/fixtures/historical) · [2.0.0 portrait fixture](../../tests/fixtures/raw/portrait-v2-replay.json) |
| IO | JPEG, still PNG, stripped TIFF and color management | Pillow, Little CMS and TIFF readers independently verify samples, metadata, alpha, orientation, bit depth and compression. Pinned ICC patches have explicit ΔE00 limits. See `tests/fixtures/icc`, `pngsuite`, `orientation` and `linear-tiff`. |
| IO | Real Bayer CR2, mosaiced and linear DNG | Hash complete planes and compare calibration to independent decoder output. Reject unsupported recording modes. Open, edit, save and export the two real DNGs through the installed CLI. Rights and digests accompany the [RAW manifest](../../tests/fixtures/raw/manifest.json). |
| Render | Geometry, lens optics and source-space masks | Asymmetric chart in all eight orientations. Independently generated marker and coverage expectations, calibrated displacements and vignette gain. Lensfun license and coefficient provenance accompany the profile. [Geometry fixtures](../../tests/fixtures/geometry/README.md) |
| Render and service | Light, tone, denoise, retouch, measurements and exact regions | Compare analytic patches and ramps, independently decoded TIFF tone curves, half-coverage blends, and exact region bytes. Check joint RGB black fractions within selected regions. Branch and reopen retouch sampling revisions. See `crates/quanta-render/tests/reference.rs` and `crates/quanta-service/tests/retouch.rs`. |
| ML | CPU segmentation and persisted coverage | Preserve the historical chart and portrait and run the per-photo IoU and negative-region gates. Each corpus records asset rights, digest and fixed prompts. [Model evaluation](../../crates/quanta-ml/README.md) |
| Agentic benchmark | Golden reconstruction scoring | Run synthetic same-size image comparisons covering missed exact blacks and unintended clipping. [Manual benchmark](../../benchmarks/agentic-drive/README.md) |
| Transports | Public requests and results, retry and recovery | Compare CLI and MCP to `schemas/v1/commands.json`; verify missing/corrupt blobs, write interruptions, permission errors, full disk, cancellation and retries. [Recovery](../../docs/RECOVERY.md) |
| Release | Resource use, distribution and installation | Check per-operation budgets, bounded malformed inputs and RustSec advisories. Verify both downloaded archives, build offline, replace and relink the RAW library, then run new and historical workflows on the packaged binaries. [Distribution](../DISTRIBUTION.md) |

## Browser rendering qualification

`scripts/check-viewer-browser` compares browser frame receipts, float pixel digests and displayed SDR sRGB samples to native renders. The PNG decoder's nonstandard gamma path uses platform power functions. For the representative `gAMA=0.65` case, the frame receipt and every RGBA8 sample match, while the float pixel digest may vary across targets. Keep the recorded decoder identity for existing projects.
