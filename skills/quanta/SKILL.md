---
name: quanta
description: Develop a single photograph with the Quanta CLI or MCP server. Use when creating or reopening a Quanta document, trying recipe edits, measuring or comparing revisions, making local masks, or exporting a developed image.
---

# Develop a photograph with Quanta

Send one JSON object per command. With the CLI, pipe the object to `quanta <command> --json -` and read the JSON reply from stdout. With the stdio server `quanta-mcp`, discover tools with `tools/list`, pass the same object to the corresponding tool (for example, `quanta_apply`), and read `structuredContent`. Paths must be accessible to the process running Quanta.

Use `quanta --schemas` for request and response fields. Once a document is open, use `describe` to discover its codec support, operation versions, renderer availability and installed models. Include an operation name and version to look up parameter units and limits. Read `resolved_plan` on supported revisions to see the normalized parameters, signal conversions, grids, mask references and dependencies. Send edits through `apply` using the recipe's node IDs.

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

## Warm the highlights

Call `discover` with `{}` for the current renderer's intent recipes, or pass the document, target revision and desired intent. The CLI command is `quanta discover --json -` and the MCP tool is `quanta_discover`.

```json
{"document":"/work/photo.quanta","revision":"BASE","intent":"warm_highlights"}
```

The returned recipe lists the `rgb_matrix` operation and a set of executable requests. Bind `document`, `base_revision` and `expected_head` to the path, branch point and observed head. In each step's `arguments`, replace strings such as `$base_revision` with the corresponding value. Use `command` as the CLI command or prepend `quanta_` for MCP. After each call, bind `captures` to the named values at their JSON Pointers in the response.

1. The `steps` render the base, create a feathered `luminance_range` mask from its linear luminance, insert `highlight_warmth` using RGB gains `[1.06, 1.0, 0.94]`, and compare the candidate with the base. These luminance limits and gains are starting values. Inspect coverage and aligned previews. Adjust the limits or intersect the mask with a spatial selection to isolate the intended area. Use `measure` to check highlight clipping when the brief calls for preserving bright texture. If `highlight_warmth` already exists in the branch, choose a unique node ID for a separate adjustment and use it in the follow-up.
2. For “half as warm, same area,” run `half_strength` from the warmth candidate. It uses `set` on `highlight_warmth` and leaves the mask attached. For other starting values, read the stored matrix from `describe` and change the matrix to `I + 0.5 * (M - I)`, where `I` is the identity matrix. This halves the linear-light adjustment at each coverage level. Compare the result with the previous candidate.
3. After choosing a candidate, bind its revision ID as `selected_revision` and run the `save` step with the observed `expected_head`. For a follow-up to an earlier saved edit, use the head observed at the start of the follow-up.

For direct matrix editing, `rgb_matrix` v1 accepts `matrix` as three rows in RGB order, or `gains` as three diagonal values in RGB order. Both produce a canonical `matrix` in the recipe. Supply one form per edit.

## Quiet green foliage

Call `discover` with `intent` set to `quiet_greens` for a `hue_grade` v1 workflow. Use the same bindings and capture rules as in the highlight workflow. The recipe inserts `foliage_chroma` with a hue range centered at 135 degrees in OKLCh, a full width of 80 degrees, and a chroma factor of 0.8. The influence tapers to zero at both edges of the range. Compare the candidate with the base and adjust the center and width to match the foliage. Attach a spatial mask if the same hue occurs elsewhere and should stay unchanged.

For “half as much, same foliage,” run `half_strength`. It sets the chroma factor to 0.9 while retaining the hue center, width and any attached mask. For a custom factor `f`, set the new factor to `1 + 0.5 * (f - 1)`. Use `shift_degrees` when the brief calls for changing the selected color's hue, and compare the result before saving.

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
