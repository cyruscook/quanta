# Back up and recover a project

A project stores its committed history in `manifest.json` and `objects/`. The root manifest points to an immutable catalog. Managed originals and materialized masks live in the object store. Render results in `cache/` and the private action cache can be rebuilt.

Call `backup` with the project path in `document` and a new directory in `destination`. Quanta verifies the captured catalog and its payloads before publishing the snapshot. Use `restore` with a snapshot and a new destination to make a verified working copy. `verify` checks the committed catalog, source, and materialized masks without invoking the renderer or inference. The three commands are also available through MCP.

For a linked project, include the source path as `linked_source`. Set `bundle_source` to `true` to embed the verified original in the copy. Pass retained revision IDs in `review_revisions` to include their verified native preview receipts and PNGs in `review/`.

Render the restored head with the same settings and compare its pixel digest to the original receipt. Materialized masks replay with `QUANTA_DISABLE_INFERENCE=1`.

## Respond to failures

| Signal | Recovery |
| --- | --- |
| `head_conflict` | Read the observed head. Inspect both candidates, choose the intended head, and submit the corresponding request. |
| `source_unavailable` | Supply the authorized external path as `linked_source`. Use `open` with `source` and `relink: true` to record a moved original after digest verification. |
| `frame_mismatch` | Render the intended revision to obtain a fresh frame and locate points within it. Recreate or reproject affected masks when their stored mapping is incompatible. |
| Missing or corrupt authoritative object | Preserve the damaged copy and restore a verified snapshot. Use the digest in the error details to identify the affected object. |
| Interrupted segmentation reply | Retry the original request with the same project-scoped idempotency key. Use a fresh key for another inference. |
| Interrupted export or filesystem error | Check free space, access and the destination, then retry with the intended replacement policy. |

The previous committed root remains authoritative when a write fails before root publication. Objects left by an interrupted transaction may remain on disk. A backup copies the reachable committed snapshot.
