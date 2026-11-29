# Back up, upgrade and recover a document

A portable backup contains the project directory, including `manifest.json` and `blobs/`. The blob store holds the exact source bytes and materialized masks. The cache can be regenerated.

1. Finish active project commands and copy the directory, or take an atomic filesystem snapshot. Save the output of `describe`, including the head, renderer version, mask IDs and recipe digest. For a pixel reference, save the render settings and full-frame pixel digest.
2. Reopen the copy using its `document` path and compare a render against the original receipt.
3. To update a revision pinned to a supported older renderer, submit `migrate` with `document` and `base_revision`. Inspect the candidate and its migration report. Render or measure the affected region, then save the chosen candidate with the observed `expected_head`. To restore the historical appearance, save the retained historical revision using the current head as the expectation.
4. Reopen once more with `QUANTA_DISABLE_INFERENCE=1`. Verify the head, materialized mask and full-frame pixel digest in a fresh process. A backup restore should pass the same checks. Keep the pre-upgrade copy until the delivered export has been independently decoded.

Use an earlier Quanta release to open a version-1 project. To start a version-2 project, import the original photograph into Quanta 4.0.

## Respond to failures

| Signal | Recovery |
| --- | --- |
| `head_conflict` | Read the observed head. Inspect both candidates, explicitly choose a new base or head, and send the corresponding request. |
| `frame_mismatch` | Render the intended revision and obtain a fresh frame ID. Resolve the points in that frame. Regenerate or reproject affected masks explicitly where the stored mapping is incompatible. |
| Missing/corrupt blob or manifest | Stop writes. Restore the manifest and its matching blobs, including the embedded source, from the same backup. Preserve the damaged copy for diagnosis. |
| Interrupted segmentation reply | Retry the original normalized request with the same document-scoped key. Use a fresh key for a deliberate new inference. |
| Interrupted export or filesystem error | Fix free space or access, inspect the destination and receipt, and retry with the intended collision policy. Reopen and hash the delivered file. |
| Invalid field, node or operation | Inspect the reported field and schema for the selected input domain. Correct the entire patch and retry from the original base. |

## Release defects

Retain the original tag, source, binaries, checksums and compatibility fixtures. Record affected renderer versions, inputs and operations. Publish the workaround with an example recovery request, then issue a new patch version after running the relevant corpus and the complete release gates. Recommend restoring an earlier head on a copy when a defect could have affected saved data.
