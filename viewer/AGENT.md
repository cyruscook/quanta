# Browser commands

Call `window.quanta.connect()` from the Viewer page to obtain a `MessagePort`. A port stays bound to the project active at connection time. Use the port to create a project from a local photograph when the Viewer has no open project. Open an existing `.quanta` folder or a Viewer project archive to compare and export revisions. Browser authoring commands require a project created from a local photograph in the Viewer. The full project ID comes from `window.quanta.project()` or from `result.document` after creation. Use this ID in subsequent command bodies.

Send `{ id, version: 3, command, request }`. The request uses the native command’s JSON body. For `open` with an original, attach the local `File` or `Blob` as `files.source` and use its name in `request.source`. Set `request.document` to the new project’s display name. Project and image exports return a `File` in `files.project` and `files.image`, respectively. Choose a local download filename for the export destination. The snapshot archive contains a `.quanta` directory that can be extracted and opened by the installed CLI or MCP server.

```js
const port = window.quanta.connect();
const documentId = '<project ID from open>';
port.onmessage = ({ data }) => console.log(data);
port.postMessage({ id: 'frame', version: 3, command: 'render', request: {
  document: documentId, revision: '<full revision ID>', long_edge: 640, targets: ['receipt'],
}});
```

The port sends `type: 'progress'` when it accepts a request, followed by `type: 'result'` or `type: 'error'`. To cancel in-flight work, send `{ id, type: 'cancel' }` with the original ID. Send `{ id, type: 'close' }` to cancel outstanding requests and close the server side. A request can finish committing before its cancellation arrives.

Use `describe` to inspect operations, models and browser limits. The port supports `open`, `describe`, `discover`, `render`, `mask`, `segment`, `grade`, `apply`, `save`, `export` and `backup`. Use `mask` with a retained `frame` ID and `geometry` to create gradients, combine selections or adjust their coverage. Use the returned `mask.id` for `overlay` or `coverage` in a render.

For point selection, render a clean sRGB frame and pass its `frame.id` to `segment` with `model: "cpu-point-v2"`. Give at least one foreground point in `positive_points` and use `negative_points` to exclude nearby background. Coordinates are pixels in the observed frame, with its first pixel center at `(0.5, 0.5)`. Use a fresh idempotency key when the prompt changes. Attach a returned mask ID with `apply`, review the revision against its parent in the Viewer, and `save` with the known `expected_head`. The project retains the raster so the masked edit can render and export without running inference again.

## Sources and delivery

For a cutout revision, choose a Transparency background in the Viewer, including white, black or a custom color. The `render` command also accepts a `background` array of three sRGB byte values and composites the preview in linear light. Export PNG or TIFF with straight alpha to carry the cutout forward.

Author from a local JPEG, still PNG, supported TIFF, or a supported CR2 or DNG original. Supply `interpretation` in `open` for untagged TIFF. Camera support includes full-size Bayer CR2 from the Canon EOS 7D and the verified Bayer and linear DNG modes. Develop Fujifilm X-Trans RAF originals in native Quanta and open their projects with stored native previews for browser review.

Browser originals are limited to 128 MiB and 24 megapixels. Previews are limited to 4 megapixels and 4096 pixels per edge. Full-resolution export uses the revision’s output grid, up to 24 megapixels and 256 MiB encoded, subject to the working-memory budget. Export options are 8-bit sRGB JPEG, 8-bit or 16-bit sRGB PNG or TIFF, and 16-bit display-linear sRGB TIFF. Use native export for revisions outside these limits.

**Adjust exposure and crop** opens a device-local preview. Drag a crop on the photograph or enter its full-resolution coordinates. Compare the resulting candidate before choosing **Save revision**.

The browser commits editing commands to IndexedDB. **Browser storage** shows the estimated site usage and offers persistent storage when supported. Keep a verified project backup before changing devices, browser profiles or site origins, or clearing site data. Use **Project tools → Export project** or `backup` to keep a portable ZIP of up to 512 MiB. Where the browser supports writable directory access, **Export to folder** asks you to choose a parent directory. Quanta writes and verifies the project objects before publishing `manifest.json`. Grant access to the same destination to resume an interrupted export. Choose a new destination if a completed project already uses that name.

For offline editing, open the Viewer once from a secure origin and wait until its service worker is active. Subsequent offline visits use the cached app shell and local project data.

## Local model packs

Use **Download grade pack** when the release offers a download. Select the ZIP in **Install model pack**. You can also select its exact `manifest.json` and ONNX files together. The viewer checks the manifest and graph hashes against the installed build’s registry. Installations are associated with this browser profile. `window.quanta.models.status()` reports the installed or missing state. Agents with local file handles can call `window.quanta.models.install(manifestFile, files)`. `describe.model_packs` includes the same availability with byte sizes.

Use `grade` to suggest a color grade for a display-referred source. The request takes `document`, `revision`, a new operation `id`, optional `strength` between 0 and 1 (default 0.45), an optional `mask` ID, and an optional `idempotency_key`. It returns an unsaved `adaptive_grade` candidate and an inference receipt. Compare the candidate, adjust the operation with `apply`, then save the chosen revision. The portable project includes the LUT needed to render or edit the grade after deleting the model pack.

The installed app shell caches the verified single-thread CPU runtime. Model files stay local and can be installed from disk while offline.

[Third-party notices and how to rebuild the viewer](./THIRD-PARTY.html)
