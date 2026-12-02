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
