# Back up, upgrade and recover a document

A portable backup consists of the original source bytes, the complete document directory (including its manifest and blob store), and access to the recorded renderer version. Keep any external profiles or calibration assets declared by that renderer. Source paths are locators. The digest identifies the bytes. The cache can be regenerated.

1. Finish any active document command and copy the directory and source together, or use an atomic filesystem snapshot covering both. Save the output of `describe`, including the head, renderer version, mask IDs and recipe digest. For a pixel reference, save the render settings and full-frame pixel digest.
2. Work on a separate copy. If the source moved, call `open` with `document`, the new `source`, and `relink: true`. Quanta checks the original bytes. A replacement image starts a new document.
3. Install the recorded 0.0.1 renderer with `scripts/install-legacy-renderer /absolute/path/quanta-0.0.1` and set `QUANTA_RENDERER_0_0_1` to the resulting executable path. Use a binary you control. Launch the CLI or MCP server with that environment. Reopen the copy and compare a render against the original receipt.
4. Submit `migrate` with `document` and `base_revision`. Inspect the candidate and its migration report. Render or measure the affected region, then save the chosen candidate with the observed `expected_head`. To restore the historical appearance, save the retained historical revision using the current head as the expectation.
5. Reopen once more with `QUANTA_DISABLE_INFERENCE=1`. Verify the head, materialized mask and full-frame pixel digest in a fresh process. A backup restore should pass the same checks. Keep the pre-upgrade copy until the delivered export has been independently decoded.

## Respond to failures

| Signal | Recovery |
| --- | --- |
| `head_conflict` | Read the observed head. Inspect both candidates, explicitly choose a new base or head, and send the corresponding request. |
| `source_digest_mismatch` | Locate the matching original and relink it. Check the digest before development. |
| Missing historical renderer | Consult the required renderer version in `describe`. Install it for exact historical rendering, or explicitly review the migration candidate if the reported comparison is unavailable. |
| `frame_mismatch` | Render the intended revision and obtain a fresh frame ID. Resolve the points in that frame. Regenerate or reproject affected masks explicitly where the stored mapping is incompatible. |
| Missing/corrupt blob or manifest | Stop writes. Restore the manifest and its matching dependency blobs from the same backup. Preserve the damaged copy for diagnosis. |
| Interrupted segmentation reply | Retry the original normalized request with the same document-scoped key. Use a fresh key for a deliberate new inference. |
| Interrupted export or filesystem error | Fix free space or access, inspect the destination and receipt, and retry with the intended collision policy. Reopen and hash the delivered file. |
| Invalid field, node or operation | Inspect the reported field and schema for the selected input domain. Correct the entire patch and retry from the original base. |

## Release defects

Retain the original tag, source, binaries, checksums and compatibility fixtures. Record affected renderer versions, inputs and operations. Publish the workaround with an example recovery request, then issue a new patch version after running the relevant corpus and the complete release gates. Recommend restoring an earlier head on a copy when a defect could have affected saved data.
