# Quanta compatibility

Quanta saves edits as immutable recipes. A document names one original, each recipe pins its renderer, and each saved mask retains the data needed to evaluate it. Linux x86-64 with the pinned Rust toolchain and baseline CPU features remains the reference target for pixel digests.

## Independent versions

| Surface | Version rule |
| --- | --- |
| Manifest | The directory's `manifest.json` has an integer `version`. Quanta 3.3 reads version-1 documents, including those written by 0.0.1, 1.x and 2.x. Unsupported format versions return `unsupported_manifest` with the observed and available versions. Future incompatible storage changes require a new manifest version and an explicit upgrade procedure. |
| Operations | The stable `type` and integer `version` identify parameter semantics, defaults, units, legal stage, and maskability. A behavioral or default change requires a new operation version. Old definitions stay discoverable while their renderer is supported. |
| Renderer | `recipe.renderer_version` pins the engine version. Quanta 3.3 creates and replays `2.0.0` recipes using the same renderer pin as Quanta 2.0.0. Its built-in `1.0.0` renderer replays recipes from Quanta 1.0.0, Quanta 1.0.1 and the subsequent gradient-endpoint fix on `main`. The `0.0.1` renderer is installed separately. |
| Commands and MCP | The JSON contract has its own major version, currently 1. CLI subcommands and their `quanta_<command>` MCP tools have equivalent input, result, and error schemas. Compatible releases may add optional request fields or result fields and add capabilities. Breaking schema or behavior changes require a new contract major. Discover operations and codecs before sending their parameters. |

Use `quanta --schemas` to get the contract version, command schemas, error schema, and operation catalog. MCP publishes the same command schemas in its tool list. Consumers should tolerate added result fields and use schemas from the service they are calling. Deprecated interfaces keep their published semantics for the rest of the contract major. A removal requires a replacement or migration path and a published change notice.

With a document and revision, `discover` lists workflows supported by that revision's pinned renderer. The `rgb_matrix`, `hue_grade`, `luminance_curve`, and `remove` operations require renderer 2.0.0. Replaying a revision containing `remove` v1 requires Quanta 3.3 or later. Its ancestry, source and mask assets use the existing document format.

Quanta can inspect historical recipes and dependencies even when the renderer or original image is unavailable. Use the newest service to write a document after upgrading. The compatibility bridge gives the 0.0.1 executable an isolated temporary copy of the relevant manifest entries, verified original bytes, and referenced blobs. It reads verified packed pixels back into the current service.

Revision labels and project IDs are optional metadata in version-1 manifests. Changing a label preserves the recipe, revision ID, renderer pin and saved head. New projects receive an ID at creation. Generating the first Viewer link for an older project records its ID under the document writer lock. A copy made after that point can open the same link, including under a different folder name. A revision-specific link requires a copy containing that revision.

## Browser review

The worker decodes JPEG and PNG originals and evaluates recipes pinned to a built-in renderer. Each displayed frame identifies its revision and renderer. The 8-bit sRGB display preview preserves transparency. Changing the surround or transparency backdrop changes only the viewing conditions.

Browser rendering accepts up to 24 million source pixels and 128 MiB of encoded source data. Fit previews have a four-million-pixel limit and a maximum edge of 4096 pixels. Quanta estimates each candidate’s working memory before rendering because geometry, retouch dependencies, and masks can add full-size buffers. A candidate can exceed the working-memory budget even when its source fits. Full-resolution exports use the revision’s output geometry. Browser export accepts up to 24 million output pixels within the working-memory budget. The export dialog can copy the equivalent native request for larger images, RAW or TIFF originals, and revisions that need a historical renderer.

For a candidate that needs native replay, render a clean sRGB frame using the matching native renderer, for example with `long_edge` set to 1600. Native Quanta atomically publishes a receipt at `cache/preview-<revision>.json`. It binds the PNG digest and dimensions to the retained revision, version, source, and frame. The viewer checks those bindings before showing a native preview. Each revision retains the last qualifying native render. Cropped regions, mask visualizations, and other profiles leave that receipt intact. Keep the cache with a portable snapshot when fallback previews are needed.

## Canonical recipes and identifiers

Quanta expands versioned operation defaults and validates fields, units, ranges, stages, and placement before publishing a candidate. Parameters are stored in sorted maps. Integers are stored as integers, floating-point values round trip as normalized JSON numbers, and negative zero is canonicalized to zero. Arrays preserve order. The recipe digest is SHA-256 over the versioned compact JSON identity containing source identity, baseline, renderer version, ordered operation definitions and parameters, mask references, and dependency digests.

The original is pinned by SHA-256 of its bytes, plane, and recorded interpretation. Moving its locator preserves source identity and recipe digests. A revision ID includes the recipe digest, parent, and operation node IDs. Node IDs are scoped to a recipe, and revision, mask, frame and inference IDs are used in their owning document. A frame binds a revision and its observed geometry, including its scaled region. Reusing an idempotency key with different normalized input returns a conflict. Repeating a valid patch against the same base deterministically selects the same candidate.

The registry declares operation units. Exposure uses EV. Pixel lengths and coordinates specify their source, processing, or output frame. Coordinates start at the top-left edge, with `[0.5, 0.5]` at the first pixel center. Reference pixel digests are over packed row-major, little-endian RGBA float32. Encoded-byte receipts identify the encoder separately from the renderer.

## Install the 0.0.1 renderer

The official 0.0.1 release publishes a frozen source bundle. The installer verifies the published archive SHA-256, builds the pinned CLI offline, and verifies the executable's version. Provide a local copy of the archive as the second argument to build without fetching it. [Quanta 0.0.1 release](https://github.com/cyruscook/quanta/releases/tag/v0.0.1)

```bash
QUANTA_RENDERER_0_0_1="$(scripts/install-legacy-renderer "$HOME/.local/lib/quanta/renderers/0.0.1/quanta")"
export QUANTA_RENDERER_0_0_1
quanta describe --json - <<'JSON'
{"document":"portrait.quanta"}
JSON
```

The current CLI accepts the absolute executable path from `QUANTA_RENDERER_0_0_1` and requires `--version` to report `quanta 0.0.1`. Set the same environment variable for the process launching `quanta-mcp`. The application never takes the executable path from a document. The executable is a trusted local installation and should come from the checksum-verified release source.

With the executable installed, `render`, `measure`, `compare`, and `export` evaluate pinned 0.0.1 revisions. These commands also support built-in 1.0.0 replay. Export uses the current supported encoder and identifies it in the result. If a required renderer is unavailable, `describe` reports `renderer_available: false`, and rendering returns `renderer_unavailable` with `details.required_renderer_version`.

## Relink, migrate, and recover

Copy the document directory and keep the original bytes available. The manifest and the content-addressed `blobs` directory are permanent. The cache can be deleted and rebuilt. When the original has moved, find its expected digest through `describe` and pass the replacement path explicitly.

```bash
quanta open --json - <<'JSON'
{"document":"portrait.quanta","source":"relocated-portrait.dng","relink":true}
JSON
```

To edit from a historical revision, first run `migrate` with its ID as `base_revision`. Migration requires both renderers. The candidate retains the recipe operations and mask references and uses the active renderer and its baseline. The report includes both pixel digests, aligned sRGB image statistics in the baseline frame, and before-and-after alpha-weighted means and clipping. A failure to verify a blob, render either revision, or compare the frames aborts the migration. Save the candidate with the observed head after reviewing the report. The prior head stays in the revision history and can be restored with `save`.

A luminance-range mask whose upstream revision is pinned to `0.0.1` remains reproducible in that renderer. Migration of a recipe using that mask reports `renderer_unavailable` because its live dependency needs the external renderer inside the active pipeline.

```bash
jq -n --arg base "$HISTORICAL_REVISION" \
  '{document:"portrait.quanta",base_revision:$base}' |
  quanta migrate --json -
```

The structured error has a stable `code`, a readable `message`, optional `field` and `node_id`, relevant `details`, and `retryable`. For a `head_conflict`, read the reported `observed_head` and review the competing revisions before retrying a save. For `source_digest_mismatch`, locate bytes with the recorded digest. For `blob_missing` or `blob_digest_mismatch`, restore the named blob from a verified backup. When `retryable` is false, repeating the same arguments against unchanged inputs cannot fix the error.

The historical corpus under `tests/fixtures/historical/` preserves manifests written by the 0.0.1 and 1.0.1 CLIs and by `main` at `e6830b0`. Each contains a materialized portrait mask, a stale original locator and a retained branch. The `main` recording includes a gradient mask whose endpoint is on the frame edge. Each `cases.json` records provenance and reference pixel digests. `scripts/record-historical-fixture` can make a fresh copy using the matching binary. A fresh recording generates a new locator and manifest digest.
