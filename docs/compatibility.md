# Quanta compatibility

Quanta supports projects, renderers, operation versions, CLI and MCP contracts, and Viewer workflows within the current major release. Projects and interfaces from earlier major releases are unsupported. Use the original major release to reopen, review, restore, or export its projects. To edit an original photograph in a newer major release, import it into a new project. Quanta provides no cross-major migration tooling.

Linux x86-64 with the pinned Rust toolchain is the reference target for exact pixel digests. Quanta 6 uses project format 3 and renderer 2.0.0.

| Surface | Version rule |
| --- | --- |
| Project | `manifest.json` names a format-1 object catalog and generation. Originals, masks, history, inference receipts and review definitions use content-addressed objects. Unsupported project versions return `unsupported_manifest`. Native versions before Quanta 6 reject catalogs containing reviews. |
| Operation | The `type` and integer `version` define parameters, defaults, units, signal contracts and legal placement. Changes to those semantics require a new operation version. |
| Renderer | Every recipe pins `recipe.renderer_version`. The active `2.0.0` renderer preserves the linear-light signal and photographic settings. |
| Commands | Contract version 3 includes verification, snapshots, render targets, linked sources, graph inspection, and review commands. `quanta --schemas` and the MCP tool list publish the current request and response schemas. |

The same JSON request works through CLI and MCP. CLI produces one JSON reply on stdout. MCP returns the same reply in `structuredContent` and may include an inline preview image. [Command schemas](../schemas/README.md)

## Source modes

`open` embeds a verified copy of the original by default. This takes additional space equal to the original’s size. `source_mode: "linked"` records the original’s digest and location. For operations that read a linked original, explicitly provide an authorized path as `linked_source`. The file must match the recorded digest. Use `open` with `source` and `relink: true` to update its recorded location.

`verify` can check the document without rendering or requiring an inference model. A copy retains the project ID, which lets the Viewer match a review link to its project. A revision-specific link requires a copy containing that revision. [Backup and recovery](RECOVERY.md)

Native Quanta develops supported Fujifilm X-Trans RAFs from the recorded photosites, including uncompressed, lossless-compressed and lossy-compressed modes. It uses the camera crop, site-level black calibration, as-shot white balance and a camera D65 profile, with three-pass Markesteijn demosaicing. Use `describe` to inspect the recording mode and calibration. The browser can review these projects through native preview receipts.

Quanta 6.4 chooses edge-aware demosaicing when opening a new Bayer photograph. Existing recipes without a `demosaic` node retain their bilinear reconstruction. The recipe also identifies the versions of highlight reconstruction, denoising and hue grading, so reopening an earlier edit keeps its original settings and rendering behavior. Use Quanta 6.4 or later to replay recipes that use its new operation versions or sampled and refined masks.

## Browser review

The browser decodes JPEG and PNG originals with the shared renderer and presents an 8-bit sRGB preview. For a linked project, select the external photograph when prompted. The Viewer checks the selected file against the recorded digest. A working-memory budget covers decoded samples, raster masks, graph checkpoints and the running operation. JPEG and PNG full-resolution exports use the revision’s output geometry and remain subject to the browser’s pixel and memory limits.

A qualifying native `render` writes a preview receipt for the saved revision. For a smaller review image, request `targets: ["preview"]` and set `long_edge` to 1600. The Viewer verifies the preview’s digest, dimensions and binding to the source and revision, then labels it as a stored native preview. Use `backup` with `review_revisions` to include selected previews in a snapshot.

## Identities

The recipe digest includes the source, renderer, normalized operation parameters and dependency digests. A revision ID also includes ancestry and authored node IDs. A frame identifies a revision and its observed geometry. Equal computational inputs can share results even when their revision and frame IDs differ. Each exact pixel digest hashes row-major little-endian RGBA float32. Encoded receipts identify the codec separately from the renderer. [Execution and cache controls](architecture.md)
