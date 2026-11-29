# Agentic editing benchmark

This manual benchmark evaluates edits from a brief and a targeted follow-up. Its runner lives at [scripts/agentic-benchmark](../../scripts/agentic-benchmark). The release qualification suite and CI run independently. [Pilot results](pilot-results.md)

## Cases

The five supplied JPEG triplets are under [cases](cases). The original filenames and file bytes are preserved. [manifest.json](manifest.json) identifies each original entry and records its SHA-256 along with the supplied ZIP digest. The extracted case directories are the repository copy.

| Case | Initial intent | Follow-up locality |
| --- | --- | --- |
| photo-01 | Upright coastal portrait, warm light, olive foreground | Cool the foam selectively |
| photo-02 | Pool framing, scan repair, greener cyan | Move the darker right pool toward blue |
| photo-03 | Black foreground, teal sky, golden mist | Ease teal in the upper sky |
| photo-04 | Deep bridge silhouette, cool sky, warm facade | Restrain cyan in the sky |
| photo-05 | Square planter composition, strong tone, rich accents | Quiet the foliage green |

The conversational briefs and follow-ups were authored for the qualitative track. The original supplied edits include target-derived geometry, patch measurements, and suggested curves. The separate reconstruction track gives those original briefs verbatim to an editor with the source. Its comparison target stays with the evaluator. Case authors should freeze new briefs and follow-ups before seeing experimental arm results.

The [extended suite](extended/briefs.json) adds 15 reference-free cases, including RAWs with verified digests. Prepare it with `python3 benchmarks/agentic-drive/extended/prepare.py /tmp/quanta-extended --raw-cache target/raw-corpus`, then pass `--suite /tmp/quanta-extended/manifest.json` to `prepare`. The two manifests together cover 20 photographs.

A supplementary manifest uses version 1 with a `cases` array. Each entry supplies a unique `id`, and paths in `source`, `brief` and `follow_up` relative to the manifest. `sha256` is an optional mapping from original filenames to digests. Reconstruction cases also supply `reference` and `reconstruction_notes`. They can optionally supply `black_point_regions`, a mapping from region names to zero-based `[left, top, right, bottom]` bounds in the reference frame, with right and bottom exclusive. Invoke the runner with `--suite /absolute/path/to/suite.json`. A RAW case should use a supported camera and capture mode. Document source provenance, permissions, and any required interpretation in its brief or companion manifest.

## Comparison

Use the same sources, frozen briefs, model and reasoning effort, visual inspection tools, hardware, and budget for the following three arms.

| Arm | Binary | Instructions |
| --- | --- | --- |
| Baseline | Release build of main at `e6830b02d5f9f345fd3388f733a9d2f90591aecc` | Historical Quanta skill, methods |
| New methods | Candidate release build | Current Quanta skill with the photographic recipe section hidden, methods |
| New methods and recipes | Same candidate binary as the new methods arm | Full current Quanta skill and intent recipe discovery |

Run the baseline first and record its exact binary digest. On the new binary, compare methods and recipe availability directly. Start an independent editor session for each case and arm. Randomize case order within each arm and alternate the order of new arms across cases. Keep the runner's metadata and score labels private. Keep the reviewer and the person assigning arm labels independent whenever practical. Record the platform, exact model and reasoning effort, source and binary checksums, search order, budget overrides and any missing cases with the run. Warmed filesystem caches and concurrent CPU load can affect runtime. Keep load comparable and run serially for latency comparisons.

### Initial edit and follow-up

The default budget is 36 Quanta calls and 360 seconds for the initial edit, and 14 calls and 180 seconds for the follow-up. Schema, help, and failed calls count. The clock starts when the coordinator issues `start`. Inspecting images, choosing parameters, and reasoning all use that phase's wall time. A successful phase requires a metered save before both limits. The initial edit must save a distinct revision. The follow-up must save a descendant of that edit, and the initial revision must still replay to the same exported bytes. A coordinator export from each saved revision uses fixed JPEG settings for review. The export and replay verification run outside the editing clock.

A phase makes only its own instruction available. Hand the editor the indicated case directory, with its source, brief, Quanta wrapper and any arm-specific instructions. The editor may view the source and Quanta previews. Keep the suite checkout, other arms, target files, and coordinator records outside the editor's visible filesystem. The staged packet and wrapper enforce the benchmark workflow for a cooperating editor. For unattended runs on Linux, pass `run --isolated` to use Bubblewrap. It makes the packet, the CLI binary and system directories available with a fresh temporary home. Set up an editor command that works in that environment. Other setups can provide their own filesystem isolation. Use separate access for the reviewer.

```sh
qbench=scripts/agentic-benchmark
git worktree add --detach /tmp/quanta-bench-main e6830b02d5f9f345fd3388f733a9d2f90591aecc
cargo build --manifest-path /tmp/quanta-bench-main/Cargo.toml --locked --release -p quanta-cli
"$qbench" prepare /tmp/quanta-baseline \
  --binary /tmp/quanta-bench-main/target/release/quanta --arm baseline \
  --editor 'model-name medium' --skill /tmp/quanta-bench-main/skills/quanta/SKILL.md
"$qbench" start /tmp/quanta-baseline photo-01 initial
# Open the returned editor directory and hand its instructions.md to the editor.
"$qbench" complete /tmp/quanta-baseline photo-01
"$qbench" start /tmp/quanta-baseline photo-01 follow-up
# Reuse the document and show the editor the newly released follow-up.md.
"$qbench" complete /tmp/quanta-baseline photo-01
```

The equivalent unattended command is `"$qbench" run --isolated /tmp/quanta-baseline photo-01 -- editor-command [arguments...]`. The editor command receives each phase's prompt on stdin and starts in the corresponding case directory. Its standard output, standard error, and exit status are coordinator records. An empty or timed-out phase stays recorded as incomplete. On the new methods arm, pass `--methods-only` and the current skill. On the new methods and recipes arm, pass the same skill without that option. Both arms can use the full operation schemas, masks and resolved plan. The methods-only wrapper excludes the `discover` help entry and command, the catalog's intent recipes, and the skill's photographic recipe section. Bash, Python 3.11+, and a Quanta CLI built for the local machine are sufficient for staging and metering. Pillow is required for reconstruction scoring.

### Blind review

Use the same reviewer for each matched comparison or record reviewer identities for separate ratings. Give each reviewer the A/B directories only and retain the key independently until scores are frozen. Compare the initial candidate edits against the source and brief at fit-to-screen and inspect relevant regions at 100%. Then compare each follow-up against its own initial image and the follow-up instruction. Use the actual full-resolution images for small repairs, fringing, and texture. For RAW sources, open the image independently to view the captured detail when needed.

```sh
"$qbench" blind /tmp/quanta-review \
  --left /tmp/quanta-baseline --right /tmp/quanta-new-recipes \
  --seed 60844 --key /tmp/quanta-review-key.json
```

Record a preference of `A`, `B`, `tie` or `neither` for each phase. Include a short concrete visual reason. Use the same rating scale for each criterion per arm.

| Score | Initial criteria | Follow-up criteria |
| --- | --- | --- |
| 2 | Brief visibly met, requested detail retained, or no meaningful visible artifacts | Targeted change met, other requested parts preserved, or no meaningful new artifacts |
| 1 | Partly met, detail somewhat lost, or minor visible artifacts | Partial change, drift elsewhere, or minor new artifacts |
| 0 | Intent missed, important detail lost, or severe visible artifacts | Targeted change missed, major drift, or severe new artifacts |

In `scores.json`, record `brief`, `details`, and `artifacts` for A and B under `initial`, and `change`, `preservation`, and `artifacts` under `follow_up`. Mark phase acceptance separately. An acceptable initial edit earns 2 on brief adherence and at least 1 each on detail and artifacts. An acceptable follow-up earns 2 on change and preservation and at least 1 on artifacts. Review dimensions and framing visually as part of the brief. Record catastrophic loss or mismatch in the reason. A technically valid save counts as completed even if the visual acceptance fails.

Report counts and denominators for completion, acceptance, preference and successful follow-ups, including the phases absent or ineligible for pairing. For wall time, tool time, tool calls and failed tool calls, report median and per-case results. Use `"$qbench" summarize /tmp/quanta-baseline` for completion and timing metrics. Time to the last successful save is available separately from total wall time. Give reasons and error codes for failed sessions and show per-case results. For additional readers, report disagreement rather than merging weakly identified scores.

### Separate reconstruction track

Pass `--track reconstruction` during `prepare` to stage the unmodified supplied edits.md as the only brief and preserve its source filename. The target JPEG is absent from the packet. This is a single editing phase. No reference is needed by the editor.

```sh
"$qbench" prepare /tmp/quanta-reconstruction --track reconstruction \
  --binary /opt/quanta/new/quanta --arm candidate --editor 'model-name medium'
"$qbench" start /tmp/quanta-reconstruction photo-01 initial
# The editor saves the reconstruction from the supplied description.
"$qbench" complete /tmp/quanta-reconstruction photo-01
"$qbench" reconstruct /tmp/quanta-reconstruction photo-01
```

Report dimensions and confirm native-scale alignment before interpreting the mean absolute RGB error and `black_point` diagnostics. Both values are `null` for different dimensions. The scorer compares decoded sRGB8 pixels at the same coordinates. Black means exactly RGB `(0, 0, 0)`. A pixel qualifies as detail when its brightest channel exceeds 3. Code values 1–3 are treated as near-black to tolerate small residuals from JPEG export. The report includes the exact black counts for both images and two directional errors.

- `missed_black_pixels` counts exact black reference pixels where any candidate channel exceeds 3. `missed_black_fraction` divides by the number of exact black reference pixels.
- `lost_detail_pixels` counts exact black candidate pixels where any reference channel exceeds 3. `lost_detail_fraction` divides by the number of reference pixels above that threshold.

A fraction is `null` when its corresponding reference population is empty. The mountain regions cover the lower foreground, ridge transition and a right-ridge patch. The bridge regions cover the left underside, lower crossbeam, right wall and a shaded wall patch. The same counts and fractions are reported for each region. Regions can overlap and their totals should be read individually. Use the matched reference and 100% detail inspection to assess ridge separation, rail edges, texture and other residuals. Keep these measurements and any target-fitted experiments separate from the brief-only human preference and follow-up results.

The [beach reconstruction](../beach-reconstruction/) preserves the historical target-fitted reference comparison as a third source of evidence.
