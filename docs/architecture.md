# Incremental execution

Quanta compiles a validated recipe and its reachable masks and retained sample revisions into a typed graph. Inputs carry roles, signal states and coordinate grids. The renderer evaluates the same graph in native Quanta and WASM for supported sources. Native CLI and MCP share one evaluation implementation for rendering, measurement, comparison, segmentation input and delivery.

The action key binds the computation and execution namespace, including the pinned renderer, toolchain inputs, resolved output settings and relevant dependency identities. The result digest covers the bytes produced. Matching computations reuse results while retaining their own revision and frame provenance. The reference route evaluates the complete output grid before cropping and serves as the exactness oracle for optimized routes.

Use `explain` with a render request’s `document`, `revision` and view settings to inspect the graph, action key and physical plan. Use `targets: ["preview"]`, `["pixels"]` or `["receipt"]` with `render` to select the delivered artifacts. Omitting `targets` requests the existing preview and packed-pixel outputs. Pass a retained `frame` to `measure` to reuse its recorded view settings.

## Regions and working memory

Exact regions can restrict output resampling and visualization to the requested pixels. A bounded set of raster pointwise operations can also develop only the corresponding source region on an unchanged grid. Sharpening propagates its cumulative footprint while preserving the reference accumulation order. RAW, spatial masks, nonlocal repair and intermediate warp steps can require whole-grid work. The physical plan shows where a regional route is available.

A warm service reuses verified decodes, selected working checkpoints and observations within byte limits. The CLI reuses eligible results through the private action cache across runs. Working checkpoints stay in the long-lived MCP service. Concurrent evaluations reserve their estimated working sets before loading pixel buffers. The bounded queue admits them in arrival order. An evaluation whose estimate exceeds the concurrency budget runs alone. The Viewer retains compact raster masks across branch switches and batches missing dependencies. Stored PNG previews carry separate provenance from live pixel evaluation.

## Cache controls

Native evaluation verifies the source and required raster payloads on every request, including cache hits. Private per-user action entries carry verified result digests and can be deleted. Packed observations above 64 MiB skip disk admission to bound the write cost of full-resolution delivery. Project catalogs, originals and masks remain authoritative for recovery.

| Control | Effect |
| --- | --- |
| `QUANTA_CACHE_MODE=off` | Disable memory and disk reuse while keeping the graph executor. |
| `QUANTA_CACHE_MODE=reference` | Use full-grid reference execution with caching disabled. |
| `QUANTA_CACHE_MODE=memory` | Use in-process reuse without touching the persistent action cache. |
| `QUANTA_CACHE_DIR` | Choose a private absolute cache directory outside project directories. |
| `QUANTA_MEMORY_CACHE_BYTES` | Set the total resident cache budget in bytes. |
| `QUANTA_WORKING_MEMORY_BYTES` | Set the concurrent native working-set budget in bytes. |
| `QUANTA_DISK_CACHE_BYTES` | Set the private action cache budget in bytes. |
| `QUANTA_TRACE=1` | Emit structured local work counts and timings on stderr. |

`quanta cache stats` reports disk use. `quanta cache verify` checks entries. `quanta cache prune --dry-run` reports cleanup without modifying files. `quanta cache clear` removes derived action entries. Diagnostic records exclude paths, prompts and image data.

SAM is optional. A configured worker verifies its checkpoint and retains the loaded model for a bounded session. One inference key can replay its committed receipt even when the model is disabled. Fresh keys run inference again and publish verified coverage as an authoritative project object. [Model setup](../crates/quanta-ml/README.md)
