# Quanta compatibility

Quanta saves edits as immutable recipes. A project embeds one original, each recipe pins its renderer, and each saved mask retains the data needed to evaluate it. Linux x86-64 with the pinned Rust toolchain and baseline CPU features remains the reference target for pixel digests.

## Independent versions

| Surface | Version rule |
| --- | --- |
| Manifest | Quanta 4.0 uses manifest version 2. The exact original bytes are stored at `blobs/<source.identity.digest>`. Version-1 projects open in earlier Quanta releases. Unsupported versions return `unsupported_manifest`. |
| Operations | The stable `type` and integer `version` identify parameter semantics, defaults, units, legal stage, and maskability. A behavioral or default change requires a new operation version. |
| Renderer | `recipe.renderer_version` pins the engine. New projects use renderer `2.0.0`. The built-in `1.0.0` renderer can evaluate recipes pinned to that version. |
| Commands and MCP | Contract version 2 removes `open.relink` and the source locator from responses. Pass `source` when creating a project. Reopen it with `document`. CLI and MCP have equivalent request, result, and error schemas. |

Use `quanta --schemas` to get the contract version, command schemas, error schema, and operation catalog. MCP publishes the same command schemas in its tool list. Consumers should tolerate added result fields and use schemas from the service they are calling.

With a document and revision, `discover` lists workflows supported by that revision's pinned renderer. The `rgb_matrix`, `hue_grade`, `luminance_curve`, and `remove` operations require renderer 2.0.0.

Each project receives an ID at creation. A copy can open the same Viewer link under a different folder name. A revision-specific link requires a copy containing that revision. Changing a revision label preserves its recipe, ID, renderer pin, and saved head.

## Browser review

The worker decodes the embedded JPEG or PNG original and evaluates recipes pinned to a built-in renderer. Each displayed frame identifies its revision and renderer. The 8-bit sRGB display preview preserves transparency. Changing the surround or transparency backdrop changes only the viewing conditions.

Browser rendering accepts up to 24 million source pixels and 128 MiB of encoded source data. Fit previews have a four-million-pixel limit and a maximum edge of 4096 pixels. Quanta estimates each candidate’s working memory before rendering because geometry, retouch dependencies, and masks can add full-size buffers. A candidate can exceed the working-memory budget even when its source fits. Full-resolution exports use the revision’s output geometry. Browser export accepts up to 24 million output pixels within the working-memory budget. The export dialog can copy the equivalent native request for larger images and for RAW or TIFF originals.

For a candidate that needs native replay, render a clean sRGB frame using the matching native renderer, for example with `long_edge` set to 1600. Native Quanta atomically publishes a receipt at `cache/preview-<revision>.json`. It binds the PNG digest and dimensions to the retained revision, version, source, and frame. The viewer checks those bindings before showing a native preview. Each revision retains the last qualifying native render. Cropped regions, mask visualizations, and other profiles leave that receipt intact. Keep the cache with a portable snapshot when fallback previews are needed.

## Canonical recipes and identifiers

Quanta expands versioned operation defaults and validates fields, units, ranges, stages, and placement before publishing a candidate. Parameters are stored in sorted maps. Integers are stored as integers, floating-point values round trip as normalized JSON numbers, and negative zero is canonicalized to zero. Arrays preserve order. The recipe digest is SHA-256 over the versioned compact JSON identity containing source identity, baseline, renderer version, ordered operation definitions and parameters, mask references, and dependency digests.

The original is pinned by SHA-256 of its bytes, plane, and recorded interpretation. Moving or copying the project directory preserves source identity and recipe digests. A revision ID includes the recipe digest, parent, and operation node IDs. Node IDs are scoped to a recipe, and revision, mask, frame and inference IDs are used in their owning document. A frame binds a revision and its observed geometry, including its scaled region. Reusing an idempotency key with different normalized input returns a conflict. Repeating a valid patch against the same base deterministically selects the same candidate.

The registry declares operation units. Exposure uses EV. Pixel lengths and coordinates specify their source, processing, or output frame. Coordinates start at the top-left edge, with `[0.5, 0.5]` at the first pixel center. Reference pixel digests are over packed row-major, little-endian RGBA float32. Encoded-byte receipts identify the encoder separately from the renderer.

## Reopen, migrate and recover

Copy the project directory, including `manifest.json` and `blobs/`. The cache can be deleted and rebuilt. Quanta verifies the embedded source against the recorded digest when reading it. Restore a missing or damaged blob from a verified backup using the digest in the error details.

To update a recipe pinned to a supported older renderer, run `migrate` with its ID as `base_revision`. The candidate retains the operations and mask references and uses the active renderer and baseline. The report includes both pixel digests, aligned sRGB image statistics, and before-and-after alpha-weighted means and clipping. Save the candidate with the observed head after reviewing the report.

Use Quanta 3.x to open a manifest-version-1 project. To work with the photograph in 4.0, create a new project from the original file.
