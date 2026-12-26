---
name: quanta
description: Develop a single local photograph with the free Quanta CLI, Viewer command port, or existing stdio MCP server. Use when creating or reopening a Quanta document, trying recipe edits, measuring or comparing revisions, collecting review feedback, making local masks, or exporting a developed image.
---

# Develop a photograph with Quanta

For local editing, use the free Quanta CLI with a local document directory. It requires no account and works offline. Send one JSON object per command. With the CLI, pipe the object to `quanta <command> --json -` and read the JSON reply from stdout. With the stdio server `quanta-mcp`, discover tools with `tools/list`, pass the same object to the corresponding tool (for example, `quanta_apply`), and read `structuredContent`. Paths must be accessible to the process running Quanta. Hosted MCP uses a separate project and upload interface. [Local CLI guide](../../docs/local-cli.md)

Use `quanta --schemas` for request and response fields. Once a document is open, use `describe` to discover its codec support, operation versions, renderer availability and installed models. Read `revision.recipe.operations` for editable nodes in order, including their IDs, types, versions, parameters and masks. Include an operation type and version to look up its stage, parameter units and limits. Read `resolved_plan` on supported revisions to see execution stages, signal conversions, grids and dependencies.

## Edit a local project in the Viewer

For browser-only work, use the version 3 `window.quanta.connect()` command port. Attach the original as a local `File` when creating a project. Use native Quanta to edit a project opened from a folder or project archive. Use the browser project ID for `document` in later requests. Run `render`, `segment` with `cpu-point-v2`, `apply` and `save`; compare candidate revisions in the Viewer before committing the head. Use **Export project** to transfer the `.quanta` directory to a native CLI or MCP session. [Browser command examples](../../viewer/AGENT.md)

The Viewer accepts JPEG, still PNG, supported TIFF and original CR2 or DNG files in verified camera modes. Check the Viewer’s 128 MiB and 24 megapixel source limits and its render budget before attempting an export. Use native Quanta to develop and export a supported RAF, and include a native preview when sharing the revision for browser review. [Source modes and limits](../../docs/compatibility.md)

## Discover photographic intents

Run `printf '%s\n' '{}' | quanta discover --json -` or call `quanta_discover` with `{}` in MCP. Read `recipes[].intent`, `title`, and `description` to find a workflow. Pass `document` and `revision` to list recipes available for a particular retained revision. Omit `revision` to use the saved head. Pass an `intent` value from the list to fetch just that recipe.

1. Read the recipe's `operation` schema and `inputs`. Bind the document path, the revision to branch from, the saved head, and any requested selections or regions.
2. Run `steps` in order. In each step's `arguments`, replace whole strings beginning with `$` with their bound JSON values. Keep objects and arrays as JSON values. Run `command` in the CLI or call its MCP equivalent by replacing hyphens with underscores and adding the `quanta_` prefix.
3. After each call, bind each key in `captures` to the value at its JSON Pointer in the response. Use the CLI response object or MCP's `structuredContent`.
4. Inspect the previews, comparisons, and measurements. Tune the operation for the actual image, and use optional follow-up steps when they fit the brief. After choosing a candidate to save, bind its revision ID as `selected_revision` and run the recipe's `save` step with the observed `expected_head`.

If no recipe matches, use `describe` to find the operations and compose the edit directly.

For RAW or scene-linear sources with bright detail, discover `roll_off_highlights` to try Filmic RGB. If the revision already has a `filmic_rgb` node, use `set` on its ID. Set scene exposure for the midtones, then compare highlight texture and shadow separation. Raise `white_ev` for more highlight headroom or lower `black_ev` to retain deeper shadows. Adjust `highlight_desaturation` while inspecting saturated highlights.

For lens correction, match the lens and sensor listed in `describe.lens_profiles` and use version 2 of `lens_distortion`, `lens_vignette`, or `lens_chromatic_aberration`. Supply focal length and, for vignetting, aperture and focus distance when known. If no profile matches, check each operation's manual coefficient units in `describe`. Compare distortion near frame edges as well as the center.

For residual purple or green edges, discover `reduce_color_fringes`. For false color in fine repeated texture, discover `reduce_fabric_moire`. Select the affected area and compare it at native resolution while checking surrounding color and texture.

Discover `pale_sky_deeper_foliage` to try separate hue ranges for the sky and foliage. Use `describe` with `operation: "hue_grade"` and `version: 2` to inspect the lightness and feather controls. Check the transition between hues in the aligned comparison.

Use `describe` for `rgb_curves` version 1 to adjust individual working RGB channels, or for `selective_color` version 1 to move sampled colors while holding nearby colors. Build the anchors from working-stage measurements. Give a color the same source and target to hold it in place, then compare both patches and their transition. [Color controls](../../docs/color.md)

Discover `correct_local_color_cast` for mixed lighting. Sample a surface expected to be neutral under the affected light, within the correction mask. Use `neutral-patch` or `quanta_neutral_patch` to get the measured working RGB before and after and the proposed edit. Check the corrected patch and areas under different light before saving.

Discover `extract_subject` to turn a retained selection into straight alpha. Inspect coverage at native scale to check fine hair, translucent materials and white-on-white edges. Use the backdrop previews to check for fringes, then adjust the edge color strength or the mask and export PNG or TIFF with `alpha_handling: "straight"`.

Discover `adaptive_photographic_grade` to try a learned color grade on a display-referred photo. Read `describe.model_packs` for the adaptive grade pack state. Call `grade` or `quanta_grade` with the base `revision`, a new operation `id`, and a `strength` between zero and one. Supply a retained `mask` if the grade should affect only the subject. Compare the returned candidate with its parent, then use `apply` with `set` to adjust strength or `set_mask` to refine the affected area. The candidate includes the resulting LUT, so the saved grade stays editable and renders with inference disabled.

Discover `dodge_and_burn` to lift or darken a broad tonal region in RAW or scene-linear working color. Measure working RGB to place the target band in stops from 18% scene gray, then adjust `ev` and confirm the change in a native-resolution comparison that includes both fine texture and the nearest strong tonal edge.

Discover `reduce_atmospheric_haze` to recover distant detail. Call `explain` or `quanta_explain` with `dehaze_node` set to the candidate node ID and read `dehaze.atmospheric_light` for its effective linear RGB light. Override it with a representative haze color measured in the upstream working signal. Set `atmospheric_light` to `null` to return to automatic estimation. Inspect the skyline and shadow colors in a native-resolution comparison, and use a retained mask to limit the edit to the hazy area.

On RAW, measure the same highlight patch with `measurement.stage` set to `capture`, `working`, and `output`. For example, on a white shirt under magenta stage light, inspect the capture `channels[].clipped_fraction` for red and blue, then check the working and output renders for the folds and their color. If the capture channels are intact, adjust exposure or Filmic RGB to fit the recorded highlight detail into SDR. If red and blue are clipped but green still records the folds, try `highlight_reconstruction` version 2. Compare the shirt with nearby unclipped areas under the same light. Keep the magenta illumination if it belongs to the scene. Where all channels saturate at capture, the original detail is unavailable.

On Bayer RAW, look for a `demosaic` node in the recipe. New Bayer imports include it. On an older revision, branch and insert the version 1 operation to compare against bilinear development. View repeating fabric or narrow lines at full resolution and adjust `false_color_suppression` if the pattern shows colored artifacts.

Discover `match_film_grain` to sample an intact part of a scan and match a masked repair. Keep the seed fixed while comparing grain size and strength at native resolution and delivery size.

Discover `refine_detail` for independent noise reduction, fine texture and broad local contrast. Pass a native output rectangle as `detail_region`. Use `describe` with `denoise` version 2 for the luminance and chroma controls. Compare skin, fabric, foliage, smooth shadows and strong edges at native size before selecting a candidate.

## Try an edit

The following request bodies use the native CLI or MCP transport. Substitute actual filesystem paths and replace uppercase placeholders with IDs copied from replies.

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

1. Give each candidate a short photographic label with `label` (for example, “Warm highlights”). Call `review-create` (`quanta_review_create` in MCP) with the candidates and their baselines. Each item is a before-and-after pair in the same project. For a linked original, include the user-authorised `linked_source` path when creating, linking or reopening a review. Record `review.id`. In a desktop host with MCP Apps, this call opens the interactive review in the conversation. To resume it later, call `quanta_review_app_open` with the same `document` and `review_id`.

   ```json
   {"document":"/work/photo.quanta","title":"Exposure options","items":[{"baseline_revision":"BASE","candidate_revision":"CANDIDATE"}]}
   ```

2. Let the reviewer compare the photographs and submit their comments. In a desktop app, yield the turn so they can interact. On their next turn, retrieve the submitted comments with `quanta_review_read`. For a client without an embedded review, share the returned `url`. The reviewer selects the matching local folder in Studio without signing in or uploading it, then returns the downloaded feedback file. Place the file with its original name in the project's `review/` directory without overwriting an existing submission. For a self-hosted Viewer, append the returned `fragment` to its URL. To wait for external feedback, call `review-wait` (`quanta_review_wait`) with a timeout inside the client's request deadline. A timeout returns `submission: null`.

   ```json
   {"document":"/work/photo.quanta","review_id":"REVIEW_ID","timeout_ms":30000}
   ```

   MCP clients that pass `_meta.progressToken` in the `tools/call` params receive a `notifications/progress` event with the message `Review submitted`. Read the final `structuredContent.submission` for the comments. The CLI writes one JSON response when the submission arrives or the timeout elapses.

3. Match each `submission.comments[].item_id` to its item in `review.items`. Use that item's `candidate_revision` as the `base_revision` for follow-up edits. Call `review-read` (`quanta_review_read`) with `document` to see past reviews and their submissions. Include `review_id` to read one review. Save only when asked, using the observed head as `expected_head`.

To name a retained revision in the viewer, call `label`. Send the same request with a different label to rename it, or use an empty string to clear it. The revision ID and saved head stay the same.

```json
{"document":"/work/photo.quanta","revision":"CANDIDATE","label":"Softer exposure"}
```

For a link to inspect a revision, call `review-link` (`quanta_review_link` in MCP) and use the returned `url`. Omit `revision` to pin the currently saved head. The recipient needs a copy of the matching project with the prepared preview. The link contains the project name and IDs; never append a filesystem path.

```json
{"document":"/work/photo.quanta","revision":"CANDIDATE"}
```

Review commands prepare the required native previews. Include all candidate and baseline IDs in `backup.review_revisions` to carry verified previews in a snapshot. For older comparisons, reopen the existing review to restore previews rather than creating another review.

## Make a local adjustment

Use the frame ID from the preview on which you chose the region. Coordinates are continuous pixels measured from the upper-left edge of that frame, with the first pixel center at (0.5, 0.5). A cropped preview has its own local coordinates. Polygon vertices must satisfy `0 ≤ x < width` and `0 ≤ y < height`. For a vertex on the last pixel of a 720-pixel-wide frame, use its center at `x = 719.5`.

- For a geometric selection, pass the frame ID and a schema-supported `geometry` to `mask`. Read `mask.id`.
- Use `gradient` for a horizon, from zero coverage at `start` to full at `end`. For local light, use `radial_gradient` version 1 with observed-frame `center`, outer `radii`, clockwise `rotation_degrees` and `feather` as a fraction of the radii. Start with 0.7 for a broad fade.
- Use `adjust` version 1 on a retained `mask` to soften the combined edge (`feather` in source pixels), select its complement (`invert`) or scale final coverage (`opacity` from 0 to 1). Inspect a `coverage` render near fine edges. Use `set_mask` to replace a node’s selection while preserving its edit parameters.
- For a sampled color selection, use the `sampled_color` geometry with `version: 1`. Set `upstream_revision` to the observation frame's revision and sample several representative colors in `include`. Use `exclude` to suppress neighboring colors such as a hedge. Adjust the OKLCh tolerances and feather using the mask schema. Use `combine` with `operation: "intersection"` to restrict the color selection to a retained spatial mask.
- Use `refine` geometry with `version: 1`, the retained input `mask` ID and the observation's `upstream_revision`. A positive or negative `offset` grows or shrinks coverage in source pixels. Set `edge_radius` to trace mixed foreground and background pixels near the boundary. Check see-through details and fine edges in a full-resolution coverage render.
- For a point-guided selection, call `segment` with the observed revision, clean sRGB frame ID, an idempotency key and foreground points in `positive_points`. Use `cpu-point-v2` on any surface. Supply `negative_points` for background when needed. Reuse the key for an identical retry and use a fresh key for changed prompts. Choose a returned ID from `mask_ids`. The retained coverage can be reused after reopening the project without inference.
- Render the mask as an overlay to check its boundaries, then attach its ID to an edit node using the node's `mask` field. If the frame is incompatible, render the target revision again and select points in the new frame.

## Retouch using a donor

For fine scratches or repeated sensor spots, discover `repair_fine_defects` and inspect brush overlays at native scale. For an intact textured blemish that needs a local tone change, discover `even_blemish_tone`.

Set `clone.params.sample_revision` to `"upstream"` to sample the candidate immediately before the clone, including its Light-stage grade. A retained revision ID supplies that revision's developed working color. If `apply` returns `clone_sample_grade_mismatch`, the repair may differ from its graded surroundings. Switch to `"upstream"` or pin a revision with the intended donor colors, then inspect the repair and its surroundings.

Use `describe` with `operation: "heal"` and `version: 2` to transfer only one spatial frequency band. Set `band` to `low` to match broad skin color and tone while retaining the target pores. Set it to `high` to replace fine defects in fabric with a clean donor whose weave aligns while retaining the target folds. Adjust `sigma` in full-resolution source pixels so the detail you want to retain falls in the complementary band. Choose a clean donor around the entire footprint, including the Gaussian neighborhood. Feather the radius or attach a mask, then compare at native scale and check texture and edges through the transition.

```json
{"action":"insert","node":{"id":"mottling","type":"heal","version":2,"params":{"frame":"FRAME","source":[260.5,130.5],"target":[360.5,135.5],"sample_revision":"upstream","radius":24,"feather":8,"band":"low","sigma":5}}}
```

## Save or deliver the selected result

To persist a chosen candidate as the editable head, call `save` with the head observed when work began.

```json
{"document":"/work/photo.quanta","revision":"CANDIDATE","expected_head":"BASE"}
```

On `head_conflict`, call `describe` to inspect the current head and its recipe. If the intent is to extend that head, reapply the intended changes against it and review the new candidate before saving.

To deliver an image, call `export` on the selected revision. Export can run before or after saving. Use a fresh destination unless replacement was requested. Check the receipt's revision, dimensions, format and destination.

Discover `match_delivery_color` to review a skin or fabric patch in tagged sRGB, Display P3, and the FOGRA39 coated offset proof. Use `profile: "display_p3"` for tagged wide-gamut JPEG, PNG, or TIFF. Set the same `gamut_mapping` on previews and exports. Use `proof: "fogra39_coated"` on an sRGB preview to inspect the print simulation.

```json
{"document":"/work/photo.quanta","revision":"CANDIDATE","destination":"/work/developed.png","format":"png"}
```

On a CLI failure or MCP `isError`, inspect `error.code`, `message` and any `field` or `node_id` before changing the request. For `renderer_unavailable`, inspect `error.details.required_renderer_version`.

Use `backup` with the project and a new destination directory to take a verified snapshot. Supply `bundle_source: true` for a linked original. Run `verify` against the snapshot, then `open` it and check the saved head before transferring it. Transfer a copy to the hosted service only when the user requests an upload.
