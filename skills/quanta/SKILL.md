---
name: quanta
description: Develop a single photograph with the Quanta CLI or MCP server. Use when creating or reopening a Quanta document, trying recipe edits, measuring or comparing revisions, making local masks, or exporting a developed image.
---

# Develop a photograph with Quanta

Send one JSON object per command. With the CLI, pipe the object to `quanta <command> --json -` and read the JSON reply from stdout. With the stdio server `quanta-mcp`, discover tools with `tools/list`, pass the same object to the corresponding tool (for example, `quanta_apply`), and read `structuredContent`. Paths must be accessible to the process running Quanta.

Use `quanta --schemas` for request and response fields. Once a document is open, use `describe` to discover its codec support, operation versions, renderer availability and installed models. Include an operation name and version to look up parameter units and limits.

## Try an edit

The following request bodies work with either transport. Substitute actual filesystem paths and replace uppercase placeholders with IDs copied from replies.

1. Open the photograph in a new document directory. Keep the source file available for replay. To reopen an existing document, send just `document`. Record the returned `head` as `BASE`.

   ```json
   {"document":"/work/photo.quanta","source":"/work/photo.jpg"}
   ```

2. Call `describe` for the intended edit.

   ```json
   {"document":"/work/photo.quanta","revision":"BASE","operation":"exposure","version":1}
   ```

3. Call `apply` to create a candidate. This example lifts exposure by 0.35 EV. Record `revision.id` as `CANDIDATE`. For alternatives, submit each edit against the same base. For cumulative changes, use the latest candidate as the next base.

   ```json
   {"document":"/work/photo.quanta","base_revision":"BASE","edits":[{"action":"insert","node":{"id":"lift","type":"exposure","version":1,"params":{"ev":0.35}}}]}
   ```

4. Call `render` on the candidate and inspect the image at `preview.path` when present, or the inline image supplied by MCP. Keep `frame.id` if the next action uses image coordinates.

   ```json
   {"document":"/work/photo.quanta","revision":"CANDIDATE","long_edge":800}
   ```

   To inspect a before-and-after pair, call `compare` with `revision` set to `BASE`, `other_revision` set to `CANDIDATE`, and `mode` set to `aligned`. Use `measure` on a named revision when the edit calls for numerical evidence.

## Make a local adjustment

Use the frame ID from the preview on which you chose the region. Coordinates are continuous pixels measured from the upper-left edge of that frame, with the first pixel center at (0.5, 0.5). A cropped preview has its own local coordinates.

- For a geometric selection, pass the frame ID and a schema-supported `geometry` to `mask`. Read `mask.id`.
- For a point-guided selection, call `segment` with the observed revision, frame ID, an available model ID, an idempotency key and foreground points in `positive_points`. Supply `negative_points` for background when needed. Reuse the key for an identical retry and use a fresh key for changed prompts. Choose a returned ID from `mask_ids`.
- Render the mask as an overlay to check its boundaries, then attach its ID to an edit node using the node's `mask` field. If the frame is incompatible, render the target revision again and select points in the new frame.

## Save or deliver the selected result

To persist a chosen candidate as the editable head, call `save` with the head observed when work began.

```json
{"document":"/work/photo.quanta","revision":"CANDIDATE","expected_head":"BASE"}
```

On `head_conflict`, call `describe` to inspect the current head and its recipe. If the intent is to extend that head, reapply the intended changes against it and review the new candidate before saving.

To deliver an image, call `export` on the selected revision. Export can run before or after saving. Use a fresh destination unless replacement was requested. Check the receipt's revision, dimensions, format and destination.

```json
{"document":"/work/photo.quanta","revision":"CANDIDATE","destination":"/work/developed.png","format":"png"}
```

On a CLI failure or MCP `isError`, inspect `error.code`, `message` and any `field` or `node_id` before changing the request. For `renderer_unavailable`, inspect `error.details.required_renderer_version` and locate the matching historical renderer. Migration requires both the historical and current renderers. Call `migrate` with the retained `base_revision` and review its pixel-change report before saving the new candidate.
