# Agentic editing pilot

Two GPT-6.2 Sol editors at medium reasoning effort covered the same 20 photographs across the three arms. One edited the five supplied JPEGs and the other edited the 15 supplementary cases. Their packets held the source and qualitative brief. The initial budget was 36 calls and six minutes. The follow-up budget was 14 calls and three minutes. The follow-up became available after the initial edit was saved and verified. The editor for each group worked through the exact-main baseline, v2 methods only, and v2 with intent discovery, in that order. Review images came from full-resolution Quanta JPEG exports.

## Completion and effort

The run was cut off at 23:21 UTC on 2026-11-28 for release. Each cell shows initial and follow-up values, respectively.

| Arm | Metered saves out of 20 per phase | Verified outputs out of 20 per phase | Median calls | Failed calls | Median seconds to save |
| --- | --- | --- | --- | --- | --- |
| Main at `e6830b0` | 20 / 19 | 20 / 19 | 11 / 7 | 21 / 1 | 175.5 / 78.3 |
| v2 methods only | 20 / 20 | 20 / 20 | 9 / 8 | 0 / 0 | 91.3 / 31.7 |
| v2 with discovery | 20 / 19 | 20 / 13 | 9.5 / 8 | 1 / 0 | 128.5 / 51.2 |

Timing and calls summarize the phases with coordinator records. The two v2 arms ran the same frozen binary. The pilot overlapped editing and build work. Reusing editors in fixed arm order lets them draw on what they learned from earlier edits, so timings describe these runs.

The baseline follow-up on Canon 7D hit the wall limit during a masked preview. The recipe arm's Canon 7D follow-up had no metered save at cutoff, and six other recipe follow-up saves awaited export or replay verification. The 13 verified recipe follow-ups reproduced their original initial export byte for byte. The baseline's 21 initial failures include 15 attempts to select the unavailable fast preview mode, three mask parameter errors, and three successful renders whose replies failed in the metering wrapper. The wrapper was repaired during the baseline and those three known attempts are included in the counts.

## Blind review

The benchmark coordinator reviewed anonymized A/B exports from the baseline and methods-only arms. Labels were randomized and held back until the scores were recorded. The reviewer inspected whole images and relevant native-size detail. There were 20 initial pairs and 19 follow-up pairs.

| Phase | Baseline preferred | v2 methods preferred | Tie | Neither | Baseline acceptable | v2 methods acceptable |
| --- | --- | --- | --- | --- | --- | --- |
| Initial | 5 | 6 | 7 | 2 | 15/20 | 16/20 |
| Follow-up | 3 | 3 | 11 | 2 | 16/19 | 15/19 |

On the supplied five, the reviewer preferred v2 methods initially for the coastal garden, the mountain mist, and the bridge. The coastal foam cooled more perceptibly in the v2 follow-up while the sand stayed golden. On the bridge, v2 produced a peach color on direct-lit tiles and kept the rough wall texture and rail edges. The baseline was preferred for the planter's rim and fine chain. The two pool edits left visible scratch remnants and both missed initial acceptance. In the extended cases, both versions still missed parts of the neutral color-chart brief and the launch-sky follow-up.

## Intent discovery

The frozen discovery arm offered **Warm the highlights**. The editors used its executable template on the coast, mist, bridge, espresso, and cat. They adapted the luminance range or added a spatial mask to protect nearby details. The espresso follow-up reused the mask and halved the table warmth. The coastal follow-up used the half-strength calculation only where the warmth mask intersected bright foam. One discovered aligned comparison returned a frame mismatch after a crop. The editor compared two same-frame candidates on retry. Visual preference between the two v2 arms was pending at cutoff. The later foliage recipe falls outside this pilot.

[Per-case results and review scores](pilot-results.json) · [Benchmark protocol](README.md)
