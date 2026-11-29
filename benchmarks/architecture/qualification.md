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
| `pointwise-roi` | Exposure and saturation followed by the same independently checked regions on a 1600 px working view. Resizing requires full source development in the current planner. |
| `source-grid-roi` | Exposure, saturation and two-pixel-radius sharpening at the source dimensions. Independently compare center and edge output with packed full-frame bytes and inspect bounded traversal and halo diagnostics. |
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

The single-sample [large corpus run](runs/3.4.0-mcp-large.json.gz) verified the actual corpus file digests and completed the ten white-balance changes on all three supported camera files. It exported three full-resolution formats from the Canon EOS 7D and both generated JPEG fixtures. On the 24 and 48 MP inputs, full-resolution exports took 58.80 s and 125.25 s and reached 1,152 and 2,277 MiB peak RSS. These are 3.4.0 observations under shared load.

## Measured incremental engine

The [native matrix](runs/) used optimized engine commit `467792c2c011e8f81c9be41b8e139ba9bb62e74d`. Every selected receipt matched the corresponding 4.0.0 oracle across full-frame reference, cache-off graph, MCP memory and persistent cache modes. The five fake-worker segment calls also replayed the same frame and mask receipts. The complete receipt hashes include v5 segmentation provenance. Cross-release comparison checks the fields present in both versions.

| Open and ten exact renders of photo 03 | Median total / p95 (s) | Subsequent median | Trials |
| --- | ---: | ---: | ---: |
| CLI persistent cache | 7.04 / 8.82 | 209 ms | 3 |
| CLI memory cache | 18.28 / 18.28 | 1,816 ms | 1 |
| CLI cache-off graph | 56.97 / 56.97 | 5,268 ms | 1 |
| CLI full-frame reference | 26.82 / 26.82 | 2,536 ms | 1 |
| MCP memory cache | 4.60 / 5.59 | 73 ms | 3 |
| MCP persistent cache | 7.21 / 7.43 | 67 ms | 3 |
| MCP cache-off graph | 47.77 / 47.77 | 4,505 ms | 1 |
| MCP full-frame reference | 24.33 / 24.33 | 2,411 ms | 1 |

Released 4.0.0 subsequent render medians were 2,837 ms for CLI and 3,145 ms for MCP. Counts distinguish reuse from host timing variation. The same eleven requests completed with one render and encode in the persistent CLI and both warm MCP arms. MCP decoded once. CLI decoded during import and on the first render, then served eighteen disk action hits on the nine repeats. The packed and PNG artifacts kept their original identities and timestamps on exact repeats. Persistent CLI retained 30,458,254 private cache bytes on this trace. The MCP memory arm retained zero private action cache bytes.

Four concurrent renders plus a measurement coalesced into one render and one encode with seven in-flight joins in the MCP memory arm. Process peak RSS was at most 265 MiB, down from 998 MiB in the released 4.0.0 runs. The observed working reservation high-water mark was 1,024,955,010 bytes with a configured 4 GiB limit.

The 20-sibling MCP run reused the upstream cut twenty times with one source decode. It took 74.91 s versus 180.03 s for the 3.4.0 single-sample comparison on the same CPU affinity. The retained history trace preserved separate revision IDs and equal recipe and pixel digests, with 1,689,072 document bytes at the end. The new sample took 42.63 s versus 16.77 s for 3.4.0.

The Canon EOS 7D variants and both large raster repeat traces matched pinned 3.4.0 receipts. The RAW trace decoded once and took 50.20 s versus 48.34 s in the 3.4.0 single sample. No intermediate demosaic reuse was observed. The 24 and 48 MP raster traces performed one render and encode each and decoded twice, because those sources exceeded the decoded-image admission budget. They completed in 6.30 and 8.40 s, compared with 25.80 and 67.84 s in the baseline samples. Full-resolution large-raster exports were measured on 3.4.0 in this report.

The CLI persistent cache full-export trace matched all three reference codecs and took a 15.30 s median, versus 13.70 s for released 4.0.0. Its first PNG wrote about 90 MB of private cache data, including developed pixels reused by the following two exports. The single cache-off and full-frame reference samples were 15.84 s and 8.46 s. The samples vary under shared load and leave the cold-path latency objective open.

The regional refinement at `9a75aa9` was rechecked through both transports. Subsequent render medians were 147 ms for persistent CLI and 63 ms for MCP memory over two trials. The cache-off source-grid and warped region traces independently matched the packed full-frame crop and released 4.0.0 receipts. On the sharpened source grid the 8×6 top-left request planned 80 output pixels including its halo. The 256×256 center used a 1,567,500-pixel cumulative prefix for the exact sharpening arithmetic. The bottom-right crop fell back to all 5,014,200 pixels. These are physical plan footprints and exactness results from the [final CLI](runs/9a75aa9-cli-source-grid.json.gz) and [final MCP](runs/9a75aa9-mcp-source-grid.json.gz) runs.

## Browser evidence

The [Chromium 156.0.8078.79 run](runs/viewer-chromium-156.json) replayed the portable photo 01 project and completed twelve A/B switches offline with the expected revision displayed. It used the viewer bundle stamped `acf1c89c3b274978ada2a56de4b77b4dd7a4840b`, the archive recipe head from the 2.0.0 benchmark, and the unchanged source in the agentic corpus. The portable fixture was assembled with `tests/viewer/safari.py` and served on loopback for `tests/viewer/performance.mjs`. The single run measured 34.1 ms median A/B switching and 57.4 ms maximum. Aggregate browser PSS peaked at 568.8 MiB across 30 samples. The working set reported no development checkpoint hits during the two initial builds.

WASM qualification covered exact float receipts for the supported 1/2/4-bit raster cases and matching Remove preview and full PNG bytes. The 8-bit gAMA case matched quantized RGBA, with the existing float `powf` difference across targets. Apple Safari was unavailable on this Linux machine.

The [WASM branch trace](runs/viewer-wasm-branch-reuse.json) exercised the same crop scenario as `tests/viewer/browser.mjs` on the 320×320 Apollo raster. Switching from a masked branch to an unmasked sibling and back at a new size requested the raster once. WASM kept 102,400 compact raster bytes and accumulated two development checkpoint hits. All three float digests matched the release native engine.

The browser conformance runs used the bundle stamped `2f0bd9f491e51221fff7778eb2c7ee4dd425daf9`. Chromium 156 passed all sixteen checks, including source provenance, portable review, raster and retouch parity, and large exports. Linux WebKit 26.5 passed JPEG and PNG snapshot playback and review-link tests. Firefox 153 passed the PNG snapshot and review-link checks in the initial run. The final Firefox JPEG run completed full-size viewing and byte-exact JPEG export after raising the two full-image test deadlines from 30 to 120 seconds. Recorded initial failures are kept alongside their passing reruns. [Initial multi-browser report](runs/viewer-browser-release-initial.json) · [Chromium rerun](runs/viewer-chromium-conformance.json) · [Firefox JPEG rerun](runs/viewer-firefox-jpeg-conformance.json)
