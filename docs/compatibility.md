# Quanta compatibility

Quanta supports projects, renderers, operation versions, CLI and MCP contracts, and Viewer workflows within the current major release. Projects and interfaces from earlier major releases are unsupported. Use the original major release to reopen, review, restore, or export its projects. To edit an original photograph in a newer major release, import it into a new project. Quanta provides no cross-major migration tooling.

Linux x86-64 with the pinned Rust toolchain is the reference target for exact pixel digests. Quanta 6 uses project format 3 and renderer 2.0.0.

| Surface | Version rule |
| --- | --- |
| Project | `manifest.json` names a format-1 object catalog and generation. Originals, masks, history, inference receipts and review definitions use content-addressed objects. Unsupported project versions return `unsupported_manifest`. Native versions before Quanta 6 reject catalogs containing reviews. |
| Operation | The `type` and integer `version` define parameters, defaults, units, signal contracts and legal placement. Changes to those semantics require a new operation version. |
| Renderer | Every recipe pins `recipe.renderer_version`. The active `2.0.0` renderer preserves the linear-light signal and photographic settings. |
| Commands | Contract version 3 includes verification, snapshots, render targets, linked sources, graph inspection, and review commands. `quanta --schemas` and the MCP tool list publish the current request and response schemas. |

The same path-based JSON request works through the local CLI and existing stdio MCP. CLI produces one JSON reply on stdout. MCP returns the same reply in `structuredContent` and may include an inline preview image. [Command schemas](../schemas/README.md)

## Source modes

`open` embeds a verified copy of the original by default. This takes additional space equal to the original’s size. `source_mode: "linked"` records the original’s digest and location. For operations that read a linked original, explicitly provide an authorized path as `linked_source`. The file must match the recorded digest. Use `open` with `source` and `relink: true` to update its recorded location.

`verify` can check the document without rendering or requiring an inference model. A copy retains the project ID, which lets the Viewer match a review link to its project. A revision-specific link requires a copy containing that revision. [Backup and recovery](RECOVERY.md)

Native Quanta develops supported Fujifilm X-Trans RAFs from the recorded photosites, including uncompressed, lossless-compressed and lossy-compressed modes. It uses the camera crop, site-level black calibration, as-shot white balance and a camera D65 profile, with three-pass Markesteijn demosaicing. Use `describe` to inspect the recording mode and calibration. The 6.6 Viewer supports RAF review through stored native previews. RAF original development and full-resolution export require native Quanta.

Quanta 6.4 chooses edge-aware demosaicing when opening a new Bayer photograph. Existing recipes without a `demosaic` node retain their bilinear reconstruction. The recipe also identifies the versions of highlight reconstruction, denoising and hue grading, so reopening an earlier edit keeps its original settings and rendering behavior. Use Quanta 6.4 or later to replay recipes that use its new operation versions or sampled and refined masks.

## Browser authoring and review

For review only, use [local Studio](local-cli.md#review-a-local-project-in-studio) with the prepared project. The separate Viewer archive supports offline authoring and export. Verify the matching `quanta-VERSION-viewer.zip` checksum, extract to an empty directory and serve **only the extracted site**, not your photo folder. From the extracted directory run `python3 -m http.server 8000 --bind 127.0.0.1 --directory viewer` and open `http://127.0.0.1:8000/viewer/`. This local site has different browser storage from the former public site; first export any browser-only project while you still have access.

Quanta Viewer can create an editable project from a local photograph. Use **Create mask** to select a subject or position a linear or radial gradient. Adjust opacity, invert the selection and inspect the overlay or black-and-white coverage. You can preview a masked exposure, compare revisions, save the selected revision and export. The local version 3 command port supports `open`, `describe`, `discover`, `render`, `mask`, `segment`, `grade`, `apply`, `save`, `export` and `backup`. The Viewer stores edits and the embedded original in IndexedDB. Open a native project or a Viewer archive to review and export revisions. For linked-project review, select the external photograph when prompted. The Viewer checks its digest against the project. [Browser commands](../viewer/AGENT.md)

The 6.6 Viewer decodes JPEG, still PNG, supported TIFF, and supported Bayer and linear DNG originals. TIFF import supports one image with interleaved 8-bit or 16-bit RGB or straight-alpha RGBA in uncompressed or Deflate strips. For an untagged TIFF, supply an explicit `interpretation` in the `open` command.

CR2 support covers the Canon EOS 7D full-size 14-bit Bayer mode. DNG support covers the uncompressed 16-bit Bayer and linear RGB reference modes and the verified Raspberry Pi HQ and Adobe-converted Canon EOS 5D Mark III modes. Camera compatibility depends on the recording mode. Consult the source restrictions in `describe` and the camera corpus. [RAW fixtures](../tests/fixtures/raw/manifest.json)

| Viewer resource | Limit |
| --- | --- |
| Encoded original and decoded source | 128 MiB and 24 megapixels |
| Live previews | 4 megapixels and 4096 pixels per edge, shown in 8-bit sRGB |
| Full-resolution image export | 24 megapixels and 256 MiB of encoded output |
| Portable project ZIP | 512 MiB |

The Viewer checks working memory for the source, requested output, masks and render plan. Complex projects can reach that limit before reaching the pixel caps. Exports use the revision’s full output grid. JPEG exports use 8-bit sRGB. PNG and TIFF support 8-bit and 16-bit sRGB, and TIFF also supports 16-bit display-linear sRGB. Use native export if the browser reaches a source or export limit. Use **Export project** to download a ZIP containing the editable `.quanta` directory, or **Export to folder** where the browser can grant writable directory access.

A qualifying native `render` writes a preview receipt for the saved revision. For a smaller review image, request `targets: ["preview"]` and set `long_edge` to 1600. The Viewer verifies the preview’s digest, dimensions and binding to the source and revision, then labels it as a stored native preview. Use `backup` with `review_revisions` to include selected previews in a snapshot.

## Model-free replay

The Viewer has built-in `cpu-point-v2` selection. The optional adaptive grade pack predicts a suggestion for a display-referred source. A segmentation receipt retains raster coverage, and an adaptive grade retains its lookup table. These objects travel with the editable project and support rendering and export after model removal, including retained rasters from native segmentation. Strength and mask adjustments reuse the stored table. Use Quanta 6.6 or later to render a revision containing the `adaptive_grade` operation. [Native model installation](../packaging/DISTRIBUTION.md)

## Identities

The recipe digest includes the source, renderer, normalized operation parameters and dependency digests. A revision ID also includes ancestry and authored node IDs. A frame identifies a revision and its observed geometry. Equal computational inputs can share results even when their revision and frame IDs differ. Each exact pixel digest hashes row-major little-endian RGBA float32. Encoded receipts identify the codec separately from the renderer. [Execution and cache controls](architecture.md)

## Engine pin and portable data

A downstream renderer pins the public commit or release, Cargo.lock, renderer ID and the operation schemas emitted by `quanta --schemas`. Retain an earlier build for replay while a new renderer is being validated. Run parity with the independent delivery reader on the Linux reference target, including original digest, revision and parent IDs, frame geometry, candidate and saved head, exact pixel digest and export receipt. Use codec-specific tolerances for qualified cross-runtime comparisons. [Release qualification](../packaging/qualification/README.md)

Import a format-3 project from a verified native snapshot or a Viewer project ZIP. A linked original needs a separately selected file that matches the stored digest. Retain revisions, labels, the head, recipe and mask data, review definitions and valid `review/feedback-*.json` sidecars. A Viewer archive can omit native artifacts. Inspect missing optional previews and feedback before handing a snapshot off. Test native round trips with `quanta verify`, `quanta open` and an export of the same saved revision, and test Viewer import within its documented limits. [Backup and recovery](RECOVERY.md)
