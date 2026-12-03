# Reference CPU qualification

The baseline was measured before the 1.0 renderer changes with the 0.0.1 release-profile CLI on Linux x86-64, an AMD EPYC 9V45, four allocated CPU cores and 16 GiB RAM. Each request launches a fresh CLI process. The full-size 14-bit CR2 is the verified 25 MB Canon EOS 7D corpus member. The long recipe applies 32 masked adjustments to the 256 × 320 reference DNG.

`scripts/benchmark --binary target/release/quanta --raw-cache "$QUANTA_RAW_CACHE" --budgets packaging/qualification/budgets.json` reports end-to-end wall time, peak resident memory from Linux wait4, and the maximum observed increase in bytes under the temporary document and destination (sampled at 10 ms). The clock includes process startup. Filesystem caches are warm across requests. Sampling gives a lower bound for very brief temporary files. Record the machine and its resource limits alongside results.

The per-request budgets were set from the recorded baseline before evaluating 1.0. Time permits 3× the baseline rounded up to seconds, with a one-second floor. Memory permits 1.6× rounded up to 16 MiB with a 64 MiB floor. Additional disk permits 1.6× rounded up to MiB with a 2 MiB floor. For a new project, the disk limit for `open` also allows one verified copy of the source. The report records its exact byte count alongside the total sampled increase. These are acceptance ceilings for the specified reference setup. Performance elsewhere depends on the host.

## Release qualification matrix

The optimized acceptance command is `scripts/check-release`. It fetches checksum-pinned camera files. Small original or third-party fixtures, author credits and license references travel with the source. The CPU matrix and recovery cases run without model downloads.

| Owner | Capability | Evidence and acceptance |
| --- | --- | --- |
| Core and store | Project storage, identity and branches | Verify that atomic backups preserve their source, masks and retained revisions. Exercise catalog publication failures and concurrent head updates. The portrait fixture checks recipe, mask and exact pixel digests. [Reference fixture](../../tests/fixtures/raw/portrait-v2-replay.json) |
| IO | JPEG, still PNG, stripped TIFF and color management | Pillow, Little CMS and TIFF readers independently verify samples, metadata, alpha, orientation, bit depth and compression. Pinned ICC patches have explicit ΔE00 limits. See `tests/fixtures/icc`, `pngsuite`, `orientation` and `linear-tiff`. |
| IO | Bayer CR2, mosaiced and linear DNG, Fujifilm X-Trans RAF | Hash complete planes and compare calibration to independent decoder output. Reject unsupported recording modes. Open, edit, save and export the real DNGs and representative uncompressed, lossless and lossy RAFs through the installed CLI. Rights and digests accompany the [RAW manifest](../../tests/fixtures/raw/manifest.json). |
| Render | Geometry, lens optics and source-space masks | Asymmetric chart in all eight orientations. Independently generated marker and coverage expectations, calibrated displacements and vignette gain. Lensfun license and coefficient provenance accompany the profile. [Geometry fixtures](../../tests/fixtures/geometry/README.md) |
| Render and service | Light, tone, denoise, retouch, measurements and exact regions | Compare analytic patches and ramps, independently decoded TIFF tone curves, half-coverage blends, and exact region bytes. Check joint RGB black fractions within selected regions. Branch and reopen retouch sampling revisions. See `crates/quanta-render/tests/reference.rs` and `crates/quanta-service/tests/retouch.rs`. |
| ML | CPU segmentation and persisted coverage | Preserve the historical chart and portrait and run the per-photo IoU and negative-region gates. Each corpus records asset rights, digest and fixed prompts. [Model evaluation](../../crates/quanta-ml/README.md) |
| Agentic benchmark | Golden reconstruction scoring | Run synthetic same-size image comparisons covering missed exact blacks and unintended clipping. [Manual benchmark](../../benchmarks/agentic-drive/README.md) |
| Transports | Public requests and results, retry and recovery | Compare CLI and MCP to `schemas/v3/commands.json`; verify missing/corrupt blobs, write interruptions, permission errors, full disk, cancellation and retries. [Recovery](../../docs/RECOVERY.md) |
| Release | Standalone CLI installation | Install the actual licensed archive on clean Linux x86-64 and macOS arm64. Rehearse edits, conditional saves, exports and verified backup in the normal install. Repeat under a separate Linux network namespace or the macOS network sandbox with service credentials cleared. The probe reports IPv4 and IPv6 socket calls made through libc and advances the test clock by 25 hours. Check exact replay and continue editing. |
| Release | Resource use, distribution and installation | Check per-operation budgets, bounded malformed inputs and RustSec advisories. Verify both downloaded archives, build offline, replace and relink the RAW library, then run a portable project and review workflow on the packaged CLI and MCP server. [Distribution](../DISTRIBUTION.md) |

## Browser rendering qualification

`scripts/check-viewer-browser` compares browser frame receipts, float pixel digests and displayed SDR sRGB samples to native renders. The PNG decoder's nonstandard gamma path uses platform power functions. For the representative `gAMA=0.65` case, the frame receipt and every RGBA8 sample match, while the float pixel digest may vary across targets.

### Browser performance on the cloud reference machine

Quanta 3.0.0 was measured with a four-vCPU, 16 GiB Linux cloud allocation, Google Chrome 158.0.8127.88, and a 1440 × 900 CSS-pixel viewport. Each sample started a fresh browser, imported a source-inclusive directory snapshot, waited for both fit frames, and switched A/B twelve times. Import latency includes digest checks and worker startup. The switch interval includes two animation frames and verifies the displayed revision ID. Memory figures are the highest observed worker linear-memory capacity and browser-wide proportional set size (PSS), sampled approximately every 300 ms.

| Input and treatment | Source decode | First fit frame | Both fit frames | Median A/B | WASM / browser PSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2740 × 1830 JPEG, retained photo-01 grade and geometry | 0.72 s | 3.22 s | 3.80 s | 33 ms | 173 / 454 MiB |
| 2740 × 1830 PNG, exposure +0.4 EV | 0.71 s | 1.48 s | 1.92 s | 33 ms | 176 / 466 MiB |
| 6000 × 4000 JPEG, exposure +0.4 EV | 2.79 s | 4.51 s | 5.40 s | 33 ms | 810 / 1095 MiB |

The first case uses the repository's photo-01 source and recorded 2.0.0 manifest. The PNG re-encodes the same photograph. The 24 MP case resizes it with Lanczos and encodes it as a quality-88 JPEG to exercise camera-sized allocation. For these treatments on this machine, the initial acceptance budget is ten seconds to the first fit frame, fifteen seconds to preload both, a 100 ms median A/B switch, and 1.5 GiB peak browser PSS. More demanding recipes can use a native fit preview.

To repeat a measurement, serve the built viewer, install the browser test dependencies, and run the following with a source-inclusive project whose saved revision has a parent. The script accepts a local or published viewer URL with a trailing slash and prints measured timings and an asset-request check.

```sh
npm ci --prefix tests/viewer
node tests/viewer/performance.mjs http://localhost:8000/viewer/ /path/to/photo.quanta
```
