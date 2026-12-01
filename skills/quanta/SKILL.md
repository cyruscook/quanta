---
name: quanta
description: Develop a single photograph with the Quanta CLI or MCP server. Use when creating or reopening a Quanta document, trying recipe edits, measuring or comparing revisions, collecting review feedback, making local masks, or exporting a developed image.
---

# Develop a photograph with Quanta

Send one JSON object per command. With the CLI, pipe the object to `quanta <command> --json -` and read the JSON reply from stdout. With the stdio server `quanta-mcp`, discover tools with `tools/list`, pass the same object to the corresponding tool (for example, `quanta_apply`), and read `structuredContent`. Paths must be accessible to the process running Quanta.

Use `quanta --schemas` for request and response fields. Once a document is open, use `describe` to discover its codec support, operation versions, renderer availability and installed models. Read `revision.recipe.operations` for editable nodes in order, including their IDs, types, versions, parameters and masks. Include an operation type and version to look up its stage, parameter units and limits. Read `resolved_plan` on supported revisions to see execution stages, signal conversions, grids and dependencies.

## Try an edit

The following request bodies work with either transport. Substitute actual filesystem paths and replace uppercase placeholders with IDs copied from replies.

1. Open the photograph in a new document directory. Quanta stores a verified copy of the source in the project. To reopen an existing document, send just `document`. Record the returned `head` as `BASE`.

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

   Send `"targets":["preview"]` when only the preview is needed or `"targets":["receipt"]` to retain the frame without writing an image artifact. Use `explain` with the same revision and view settings for graph dependencies and region planning.

   To inspect a before-and-after pair, call `compare` with `revision` set to `BASE`, `other_revision` set to `CANDIDATE`, and `mode` set to `aligned`. Use `measure` on a named revision when the edit calls for numerical evidence.

## Revise an earlier step

Call `describe` with the full ID of the retained revision whose complete pipeline you want to keep. For example, to revise exposure in a candidate that also includes contrast and sharpening, describe that candidate and find the exposure node in `revision.recipe.operations`. Use the saved `head` returned by `describe` as `expected_head` if you later save. The selected revision and saved head can differ.

```json
{"document":"/work/photo.quanta","revision":"REVIEWED","operation":"exposure","version":1}
```

If the inspected exposure node is `lift`, send this `apply` request to change its EV to 0.2. Use the inspected candidate as `base_revision` so the new revision inherits its later operations. `set` merges supplied parameters into the existing node and retains its position and attached mask. The returned child names `REVIEWED` as its `revision.parent`. The base remains available for comparison, and `save` selects the editable head.

```json
{"document":"/work/photo.quanta","base_revision":"REVIEWED","edits":[{"action":"set","node_id":"lift","params":{"ev":0.2}}]}
```

Use the following `edits` entries for structural changes. These examples assume `lift` is an exposure node in the light stage and `contrast-pass` is a new ID. For `move` and `remove`, inspect a revision where `contrast-pass` already exists or place the edit after its `insert` in the same request.

| Change | Entry in `edits` |
| --- | --- |
| Insert directly after `lift` | `{"action":"insert","after":"lift","node":{"id":"contrast-pass","type":"contrast","version":1,"params":{"factor":1.1}}}` |
| Append to the end of the light stage | `{"action":"insert","node":{"id":"contrast-pass","type":"contrast","version":1,"params":{"factor":1.1}}}` |
| Move `contrast-pass` to immediately after `lift` | `{"action":"move","node_id":"contrast-pass","after":"lift"}` |
| Move `contrast-pass` to the start of the light stage | `{"action":"move","node_id":"contrast-pass"}` |
| Remove `contrast-pass` | `{"action":"remove","node_id":"contrast-pass"}` |

Placement anchors must belong to the same stage as the inserted or moved node. To insert before the first node in a stage, send an `insert` followed by a `move` without `after` in the same request. To insert before another node in a stage, use its preceding same-stage node as the `after` anchor. An edit batch applies in order and publishes a candidate only if validation succeeds.

Check `revision.recipe.operations` in the result and compare the new revision with `REVIEWED`. Later nodes run on the revised image, so inspect their effect in the new candidate. If validation reports an incompatible mask, crop or retouch dependency, inspect its frame and grid before changing the recipe.

## Review a candidate with someone

1. Call `review-create` (`quanta_review_create` in MCP) with the candidates and their baselines. Each item is a before-and-after pair in the same project. Record `review.id` and give the reviewer the returned `url`. For a self-hosted viewer, append the returned `fragment` to its URL.

   ```json
   {"document":"/work/photo.quanta","title":"Exposure options","items":[{"baseline_revision":"BASE","candidate_revision":"CANDIDATE"}]}
   ```

2. Have the reviewer open the link, authorize the matching live project folder, and submit their comments. A reviewer working from an imported snapshot can download the feedback file and send it back. Place the file with its original name in the project's `review/` directory. Call `review-wait` (`quanta_review_wait`) while they review. It returns as soon as feedback is available. A timeout returns `submission: null`, so you can wait again using the same ID. Set the timeout to fit the client's request deadline.

   ```json
   {"document":"/work/photo.quanta","review_id":"REVIEW_ID","timeout_ms":30000}
   ```

   MCP clients that pass `_meta.progressToken` in the `tools/call` params receive a `notifications/progress` event with the message `Review submitted`. Read the final `structuredContent.submission` for the comments. The CLI writes one JSON response when the submission arrives or the timeout elapses.

3. Match each `submission.comments[].item_id` to its item in `review.items`. Use that item's `candidate_revision` as the `base_revision` for follow-up edits. Call `review-read` (`quanta_review_read`) with `document` to see past reviews and their submissions. Include `review_id` to read one review. Save only when asked, using the observed head as `expected_head`.

To name a retained revision in the viewer, call `label`. Send the same request with a different label to rename it, or use an empty string to clear it. The revision ID and saved head stay the same.

```json
{"document":"/work/photo.quanta","revision":"CANDIDATE","label":"Softer exposure"}
```

For a link to inspect a revision, call `review-link` (`quanta_review_link` in MCP) and use the returned `url`. Omit `revision` for a project link. The viewer can use a matching recent folder, have the reviewer authorize a local folder, or import a snapshot that includes the requested revision.

```json
{"document":"/work/photo.quanta","revision":"CANDIDATE"}
```

To make a preview available when the browser cannot render a candidate, run the native `render` command on that revision with a suitable `long_edge` such as 1600 and the default sRGB profile. Quanta records the clean full-image preview in the document’s cache with its revision and renderer version. Include the desired revision IDs in `backup.review_revisions` to carry the verified previews in a portable snapshot.

## Make a local adjustment

Use the frame ID from the preview on which you chose the region. Coordinates are continuous pixels measured from the upper-left edge of that frame, with the first pixel center at (0.5, 0.5). A cropped preview has its own local coordinates. Polygon vertices must satisfy `0 ≤ x < width` and `0 ≤ y < height`. For a vertex on the last pixel of a 720-pixel-wide frame, use its center at `x = 719.5`.

- For a geometric selection, pass the frame ID and a schema-supported `geometry` to `mask`. Read `mask.id`.
- For a point-guided selection, call `segment` with the observed revision, frame ID, an available model ID, an idempotency key and foreground points in `positive_points`. Supply `negative_points` for background when needed. Reuse the key for an identical retry and use a fresh key for changed prompts. Choose a returned ID from `mask_ids`.
- Render the mask as an overlay to check its boundaries, then attach its ID to an edit node using the node's `mask` field. If the frame is incompatible, render the target revision again and select points in the new frame.

## Sample a clone donor

Set `clone.params.sample_revision` to `"upstream"` to sample the candidate immediately before the clone, including its Light-stage grade. A retained revision ID supplies that revision's developed working color. If `apply` returns `clone_sample_grade_mismatch`, the repair may differ from its graded surroundings. Switch to `"upstream"` or pin a revision with the intended donor colors, then inspect the repair and its surroundings.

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

## Remove a distraction

Call `discover` with `intent` set to `remove_distraction`. Render the intended base revision and use its returned `frame.id` for the masks and guides. Paint the target with a `brush` or trace it with a `polygon`. For tighter control, create a sampling mask over suitable donor material, and a protection mask over details that must stay intact. A `combine` mask can unite several donor regions. Inspect each overlay on the base. Target feathering blends the repair into the original. Any positive protection coverage excludes that pixel from both repair and sampling, and any positive sampling coverage makes an otherwise eligible donor available.

For a beam crossing clouds, a ridge, snow and decking, keep one continuous target mask. In `remove` v2, use `donor_regions` to pair a mask over each part of the target with a sampling mask covering matching material. The first region with any positive target coverage supplies that pixel's donors. Unassigned target pixels use the global sampling mask, or any eligible donors if it is omitted. Eligible donors lie outside the entire target and protection masks. Use a ridge region with donors from both sides of the visible ridge and draw a guide through the beam. Mark deck seams with separate guides. Protect the sleeve and furniture. For a zipper pull, make a second node with nearby fleece as its sampling region and the wrist as its protection region. Use native-resolution inspection to judge the knit and grain.

The following `apply` example uses example coordinates in the observed frame. Substitute the real frame ID, mask IDs and guide points. Omit the sampling mask to let Quanta find donors outside the target and protected areas.

```json
{"document":"/work/photo.quanta","base_revision":"BASE","edits":[{"action":"insert","node":{"id":"beam","type":"remove","version":2,"mask":"TARGET_MASK","params":{"donor_regions":[{"target_mask":"SKY_SPAN","sampling_mask":"CLOUD_DONORS"},{"target_mask":"RIDGE_SPAN","sampling_mask":"RIDGE_DONORS"},{"target_mask":"SNOW_SPAN","sampling_mask":"SNOW_DONORS"}],"sampling_mask":"DECK_DONORS","protection_mask":"SLEEVE_MASK","frame":"FRAME_ID","guides":[[[220,140],[260,147],[298,155]]],"grain":1}}}]}
```

Quanta stores the guides in source coordinates and samples the working image entering that node. Set `grain` between 0 and 1 to adjust the transferred fine detail. To inspect a few hundred pixels at native scale, call `compare` in `aligned` mode with a `region` on the full output grid and omit resize dimensions. Omit both the region and resize dimensions for a full-resolution render.

To revise the repair, branch from the reviewed candidate. To add regional donors to a v1 repair, replace the node with v2 and carry over its target mask, parameters and placement. Use `set` to adjust grain, guides, or mask assignments. Set an optional mask ID to `null` to clear it or supply `guides: []` or `donor_regions: []` to clear the corresponding list. Use `{"action":"set_mask","node_id":"beam","mask":"NEW_TARGET_MASK"}` to replace the target in place. Use `{"action":"remove","node_id":"beam"}` to discard that repair and keep later nodes. Compare before saving the chosen candidate.

## Make a silhouette

Call `discover` with `intent` set to `make_silhouette`. Use the same bindings and capture rules as in the highlight workflow.

1. Render the base with `long_edge: 800` and trace the outline in that frame to bind `subject_geometry`. A polygon with a small feather is a useful starting point. Include bright patches or openings that the brief calls for blackening. Use a subtraction mask to preserve openings that should show the background. For a segmented or previously created mask from a compatible frame, bind its ID as `subject_mask` and skip the recipe's `mask` step. Check the overlay across the photograph and the coverage preview at native resolution. Refine the outline and feather if the overlay misses pixels that should become black or crosses into the protected area.
2. Bind `edge_region`, `interior_region`, and `protected_region` as `{x, y, width, height}` rectangles on the full native output grid. Choose a rectangle that crosses the outline, one inside the intended black area away from the feather that includes any bright opening, and one in the neighboring area to protect. Use a native render with no resize dimensions to locate these regions. The recipe compares both the overview and an aligned native-resolution crop, and measures both the intended interior and the protected area. Run additional small measurements if the subject has multiple openings or edges to inspect.
3. For a solid black silhouette, the recipe inserts an `rgb_matrix` node with gains `[0, 0, 0]` using `subject_mask`. Full coverage sets linear RGB to zero regardless of its input brightness. Partial coverage blends with the original along the edge and retains alpha. Check `black.exact_fraction` and `black.near_fraction` in the captured `silhouette_interior` measurement. Compare `protected_before` with `protected_after`. The recipe sets `black_threshold_srgb8` to 3, so near-black requires all three output channels to be at most 3 on the 8-bit sRGB grid. Measuring the intended interior rectangle without the adjustment mask exposes gaps in the mask. Inspect the native crop for edge spill or halos.
4. For a silhouette with visible ridge texture, run `steps` through the `protected_before` capture, then run `texture_preserving`. It branches from the base with a masked `luminance_curve` whose flat black toe reaches a working luminance of 0.20. Values above the toe retain differences in brightness. Adjust the toe after inspecting the selected region and compare `textured_interior` with the intended look and `protected_textured` with the baseline. Bind the chosen revision as `selected_revision` and run `save` after the coverage, edge, and neighbor checks.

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

On a CLI failure or MCP `isError`, inspect `error.code`, `message` and any `field` or `node_id` before changing the request. For `renderer_unavailable`, inspect `error.details.required_renderer_version`.
