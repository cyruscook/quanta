# Q-001 architecture qualification

This benchmark replays fixed requests through the public CLI and MCP interfaces. It complements the [release tests](../../packaging/qualification/README.md), the [viewer performance test](../../tests/viewer/performance.mjs), and the [agentic benchmark](../agentic-drive/README.md). The five benchmark photos are shared with the agentic benchmark. The requests here are scripted, so the results measure engine work without agent tool selection or token generation.

## Reproduce a native run

Build each revision into a separate target directory. The baseline is the 3.4.0 release commit `dcc72d2bd53f3e271f11e5c13ae871cc8a0ff0ee`. The pre-RFC 4.0.0 comparison is `e88b8bbc6275cb7c79d7362111b6d38c6dc3451b`.

```sh
git worktree add --detach /tmp/quanta-3.4.0 dcc72d2bd53f3e271f11e5c13ae871cc8a0ff0ee
(
  cd /tmp/quanta-3.4.0
  cargo build --release --locked -p quanta-cli -p quanta-mcp
)
python3 tests/fixtures/raw/fetch_large.py /tmp/quanta-raw
python3 benchmarks/architecture/prepare_jpeg.py /tmp/quanta-jpeg
python3 benchmarks/architecture/run.py \
  --binary /tmp/quanta-3.4.0/target/release/quanta-mcp --transport mcp \
  --commit dcc72d2bd53f3e271f11e5c13ae871cc8a0ff0ee --toolchain "$(rustc --version)" \
  --repetitions 3 --raw-cache /tmp/quanta-raw --dataset /tmp/quanta-jpeg/sha256sums \
  --output /tmp/quanta-3.4.0-mcp.json
```

Use the same CPU affinity and dataset for each arm. Set `--transport cli` and point to `quanta` for fresh processes. For the incremental engine, set `--cache-mode reference` for the full-frame oracle, `off` for cache-free evaluation, `memory` for L1 only, and `enabled` for L1 plus persistent L2. With `enabled`, the CLI preserves the same temporary cache directory across commands while restarting the executable, which exercises process-restart reuse. Use `--oracle` with the report from the corresponding reference transport to check exact receipts. Use `--diagnostics` to include structured engine counters. Add `--assert-reuse` on L1 MCP and L1+L2 CLI/MCP runs to require one render and preview encode on each ten-render benchmark photo, and detect repeated artifact publication. These runs also check the working reservation limit and in-flight render coalescing if the concurrent MCP workload is selected. For isolated fresh CLI commands it allows one source decode on import and one on the first render. Persistent MCP admits these decoded sources and requires one decode. Collect primary timings with the same diagnostics setting in each arm. Reports record both the complete normalized receipt hash and the hash used for cross-arm comparison. Open and describe compare source identity, revision and renderer fields to accommodate the change from linked originals in 3.4 to managed imports in 4.0. Segment compares all retained public fields and records the three additive provenance fields separately.

Each scenario gets a separate empty document and cache for each repetition. The benchmark uses a warm filesystem, with source validation warming file pages before timing. It runs one scenario at a time. MCP initialization is recorded separately, and the CLI timings include process startup. The host page cache retains its normal state across trials. Each arm records build settings, binary and workload digests, operating system, processor flags and affinity, cgroup limits, per-request elapsed time, document/cache bytes, artifact sizes, and process peak RSS. CLI RSS comes from Linux `wait4`. MCP RSS is the server's lifetime high-water mark. These figures exclude separate sampling of worker-process memory. The retained byte counts are logical file sizes at trace completion.

The report contains raw samples and the nearest-rank p95. Three samples are suitable for reproducibility checks and provisional observations. Collect at least 20 for a p95 estimate and record CPU contention when comparing absolute latency. Command elapsed time excludes the harness's receipt hashing and local file verification. A report path ending in `.gz` writes compressed JSON, which `--oracle` also accepts. The concurrent MCP batch measures elapsed time from first request through the final response. The harness verifies SHA-256 of source files, packed output and encoded artifacts, and independently slices packed RGBA f32 rows to check the exact regions.

The released Linux binaries can also serve as comparators. The 3.4.0 release archive SHA-256 is `dce7158cf1b214a4b2713b99a30fcf8cf71660258fbf798c1d4359538ada741f`. The 4.0.0 archive SHA-256 is `bfaaa6861d8197dc4699cc2d79f9b30db996c7dc14072b83d6a905e8270ef67e`. Their BUILDINFO files record Rust 1.91.1 `ed61e7d7e` on `x86_64-unknown-linux-gnu` and glibc 2.39. [3.4.0 release](https://github.com/cyruscook/quanta/releases/tag/v3.4.0) · [4.0.0 release](https://github.com/cyruscook/quanta/releases/tag/v4.0.0)

## Coverage

| Scenario | Evidence |
| --- | --- |
| `repeat-01` through `repeat-05` | Open and repeat ten exact 1600 px observations on each benchmark photograph. The report records receipts and detects replacement of an identical artifact path. |
| `late-siblings` | Twenty distinct finish settings share a 32-operation masked prefix. Render each branch at 1600 px. |
| `raw-white-balance`, `raw-wb-*` | Ten balance changes on the small committed RAW fixture or a verified camera RAW/DNG. The camera inputs are checked against the conformance corpus manifest. |
| `pointwise-roi` | Exposure and saturation followed by the same independently checked regions on a 1600 px working view. This isolates the eligible bounded regional path. |
| `oriented-warp-roi` | EXIF-oriented source, perspective warp, crop, sharpen and three output profiles and sizes. A separate check compares 8×6 top-left and bottom-right regions and a 256×256 center region to full-frame bytes. |
| `mixed-observations` | Nonlocal guided repair, render, measure, statistics compare, five segmentation prompt refinements with distinct keys, then export and save. This uses the deterministic transport worker for mask and wire parity. Production SAM timing needs real verified weights. |
| `full-export`, `raw-full-export`, `export-jpeg-*` | Full-resolution PNG, JPEG and TIFF, each verified against its receipt. |
| `mcp-fanout` | Four concurrent identical renders plus measure. All render results and the measure frame must agree. Inspect engine diagnostics for queue, memory and coalescing evidence. |
| `retained-history` | Optional 500 changes alternating two recipes, followed by describe and render for the first and last retained candidates. |
| `repeat-jpeg-24mp`, `repeat-jpeg-48mp` | Twenty-four and 48 MP raster load fixtures generated from photo 03. The provided generator records SHA-256 after deterministic resizing and JPEG encoding under the installed Pillow/libjpeg versions. |

The verified camera corpus tops out at the Canon EOS 7D, 5360×3516 sensor pixels. The 24/48 MP JPEGs exercise large raster processing on resampled content. With Pillow 13.0.0 and libjpeg compatibility version 6.2, the generated SHA-256 values were `651ba837ddb66d811295505c9077655899a9b6f087e0684a95288b27e02f3bc6` and `342135f06b4cc3a293634d5c43a683540437968a6589c1b9803c5ca55a5f95a1` respectively. Camera RAW cases at 24 MP and 45–64 MP require additional supported fixtures and independent conformance digests. Their qualification remains open.

Regional exactness is a pixel and geometry gate. Lower resource cost requires a qualified executor and counters that show the requested footprint. The complete release suite also covers historical renderer pins, source and export protections, independent codec verification, trust boundaries, and failure handling. Complete target and browser qualification requires running the existing release and browser suites with the built artifacts.

## Measured baseline

The release evidence under [runs](runs/) was collected on an AMD EPYC 7763 KVM guest running Debian 13.7, with a four-vCPU quota and a 16 GiB cgroup limit. Trials used one pinned vCPU each and the x86-64 baseline compiler features. Other work shared the guest during the run, so the elapsed times below are provisional.

| Persistent MCP workload | 3.4.0 median / p95 (s) | 4.0.0 median / p95 (s) |
| --- | ---: | ---: |
| Open and ten exact renders of photo 03 | 34.36 / 48.07 | 30.38 / 35.93 |
| Four concurrent renders and measure | 9.65 / 10.71 | 9.35 / 9.50 |
| Mixed observations and exports | 9.56 / 15.98 | 13.40 / 14.75 |
| Orientation and warped regions | 0.71 / 0.80 | 0.50 / 0.65 |

Each cell has three trace samples. All 40 comparable MCP request/response hashes agree across releases. The repeated photo 03 trace rewrote two existing artifacts per subsequent render. Both releases reached 998 MiB process peak RSS during the concurrent render trace. The uncompressed report content includes each raw request, measurement and exactness fingerprint.

| Fresh CLI workload | 3.4.0 median / p95 (s) | 4.0.0 median / p95 (s) |
| --- | ---: | ---: |
| Open and ten exact renders of photo 03 | 42.76 / 45.94 | 29.26 / 29.39 |
| Full-resolution PNG, JPEG and TIFF | 18.82 / 19.53 | 13.70 / 20.03 |
| Orientation and warped regions | 0.87 / 2.04 | 0.86 / 0.90 |

All 28 comparable fresh CLI step hashes agree across the two releases. The broader 3.4.0 MCP sample also completed all five photographs, the twenty late siblings, ten white-balance changes and a 506-request retained-history trace. The late-sibling sample took 180.03 s and retained 618,176,077 document bytes. The 4.0.0 CLI coverage sample records the same sibling trace and 10 white-balance variants on the checked-in RAW fixture.

## Browser evidence

The [Chromium 156.0.8078.79 run](runs/viewer-chromium-156.json) replayed the portable photo 01 project and completed twelve A/B switches offline with the expected revision displayed. It used the viewer bundle stamped `acf1c89c3b274978ada2a56de4b77b4dd7a4840b`, the archive recipe head from the 2.0.0 benchmark, and the unchanged source in the agentic corpus. The portable fixture was assembled with `tests/viewer/safari.py` and served on loopback for `tests/viewer/performance.mjs`. The single run measured 34.1 ms median A/B switching and 57.4 ms maximum. Aggregate browser PSS peaked at 568.8 MiB across 30 samples. The working set reported no development checkpoint hits during the two initial builds.

WASM qualification covered exact float receipts for the supported 1/2/4-bit raster cases and matching Remove preview and full PNG bytes. The 8-bit gAMA case matched quantized RGBA, with the existing float `powf` difference across targets. Apple Safari was unavailable on this Linux machine.

The [WASM branch trace](runs/viewer-wasm-branch-reuse.json) exercised the same crop scenario as `tests/viewer/browser.mjs` on the 320×320 Apollo raster. Switching from a masked branch to an unmasked sibling and back at a new size requested the raster once. WASM kept 102,400 compact raster bytes and accumulated two development checkpoint hits. All three float digests matched the release native engine.
