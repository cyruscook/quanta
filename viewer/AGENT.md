# Browser commands

Call `window.quanta.connect()` from the viewer page to obtain a `MessagePort`. A port stays bound to the active project at connection time. If the viewer has no open project, use the port to create one from a local photograph. The full project ID comes from `window.quanta.project()` or from `result.document` when you create it. Use this ID in subsequent command bodies. Open the project in the viewer before connecting if it already exists. A live folder or an imported snapshot can be inspected immediately. Choose **Make editable copy** to edit it using local browser storage.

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

Use `describe` to inspect operations, available models, and browser limits. The first browser workflow supports `open`, `describe`, `discover`, `render`, `segment` with `cpu-point-v2`, `apply`, `save`, `export`, and `backup`. Pass the retained `render` result’s `frame.id` to `segment`. Click coordinates are pixel positions on that developed display frame. Supply an idempotency key per distinct set of points. Insert or update a node with the resulting mask ID, review the revision against its parent in the viewer, then use `save` with the known `expected_head`.

The browser commits editing commands to IndexedDB. Export a project archive to keep a copy outside the browser. For offline editing, open the viewer once from a secure origin and wait until its service worker is active. The browser uses the installed app shell and local project data during subsequent offline visits.

## Local model packs

Use **Download grade pack** when the release offers a download. Extract the files, then use **Install model pack** and select its exact `manifest.json` and ONNX files together. The viewer checks the manifest and graph hashes against the installed build’s registry. Installations are associated with this browser profile. `window.quanta.models.status()` reports the installed or missing state. Agents with local file handles can call `window.quanta.models.install(manifestFile, files)`. `describe.model_packs` includes the same availability with byte sizes.

Use `grade` to suggest a color grade for a display-referred source. The request takes `document`, `revision`, a new operation `id`, optional `strength` between 0 and 1, an optional `mask` ID, and an optional `idempotency_key`. It returns an unsaved `adaptive_grade` candidate and an inference receipt. Compare the candidate, adjust the operation with `apply`, then save the chosen revision. The portable project includes the LUT needed to render or edit the grade after deleting the model pack.

The installed app shell caches the verified single-thread CPU runtime. Model files stay local and can be installed from disk while offline.

Where the browser supports writable directory access, **Export to folder** asks you to choose a parent directory. Quanta writes and verifies the project objects before writing `manifest.json`. Select the same folder to resume an interrupted export. An existing project remains intact. Use **Export project** to download a ZIP on browsers without the directory picker.

Install the MediaPipe portrait pack to use `segment` with model
`mediapipe-portrait`. Pass one display-frame point in `positive_points` and
leave `negative_points` empty. The receipt's `named_masks` maps the person,
hair, body-skin, and clothing region names to raster mask IDs. A point inside
a detected face also yields face-skin, left-eye, right-eye, and lips. The
receipt records the detected faces with frame bounds and a selected face ID.
Use one of those mask IDs in `apply`, then compare and save the revision as
usual. The portable project retains the accepted coverage.

Use `style-preview` with the same attached reference, revision, strength and mask to inspect a 384-pixel result in `files.preview`. No candidate revision is created.

Use `style` with the reference-style pack to create a native-scale look from a local JPEG or PNG. The request accepts `document`, `revision`, a new operation `id`, `reference` (the local file name), optional `strength` in [0, 1], and an optional `mask`. Attach the reference `File` in `files.reference`. Inference uses up to 1024 pixels per axis from a display-referred revision before geometry and output edits. The dispatcher reports per-tile progress and returns a candidate plus its inference receipt. Its retained source-grid tiles permit later replay and strength edits even after removing both the pack and reference.


With the FFDNet color pack installed, `learned-denoise` takes a retained revision, an operation ID, `sigma` in 8-bit sRGB levels, optional `strength` and an optional retained mask. Review the candidate at native scale and save it separately. The editable strength blends in linear sRGB, and saved tiles replay without inference. The current command supports developed display-referred originals up to 1024 pixels per axis. Develop a RAW source and render a display-referred original before creating a denoising project.

For a local generative repair, render a receipt on the native grid. On a large image, pass a native-grid `region` around the defect. Create a target brush or rectangle mask on that frame. Call `generative-repair` with `revision`, `mask`, the operation `id`, and a `target` rectangle in that frame’s local coordinates. Keep the target bounding box within 208 pixels per side. Install the verified MI-GAN pack for regions that need learned fill. Inspect the generated candidate and its reported repair method before saving it. To revise the blend, set the repair node’s `strength` through `apply`.
