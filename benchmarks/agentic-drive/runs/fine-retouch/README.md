# Fine retouch qualification

## Pool scan

GPT-6.2 reran the original pool brief with the packaged Quanta 6.2.0 CLI before choosing a repair method. The first edit cropped to 2440 × 1830 at the native scale, increased contrast, shifted the pool toward greener cyan and traced 21 local marks with native-scale brush masks. The first clone pass left visible residues. Reviewing the coverage exposed missed ends on the right cloud curl and around the surf and pool. Some pixels inside the large loop mask also received parts of the same scratch through the translated clone donor. Subsequent native-scale review refined seven brush traces. [Original brief](../../cases/photo-02/brief.md) · [Marked coordinates](pool-marks.json)

The replay applies both sets of marks to Clone and Repair. The reviewed Repair cleared the strongest cloud strands and pool speck. The surf strand was removed, with a small texture discontinuity in the foam, and a faint fleck remains below the cloud loop. The Repair PNG changed 11,938 pixels and matched the graded input on every pixel outside the revised brush marks. The eight tone and color patches are within three rounded RGB code values per channel of the supplied edited reference. The final JPEG follow-up held the left pool patch at `162, 182, 185` and changed the right pool patch from `96, 143, 161` to `96, 143, 165`. The location evidence comes from the scan and its edit notes. The scan has no clean original for independent repair error measurements. [Pool replay](pool.py) · [Export digests](pool.json)

![Native-scale crops of the cloud loop, right curl, surf strand and pool speck across the 6.2.0 Clone and 6.4.0 Repair passes.](pool-crops.png)

## Measured repairs

The beam and zipper use the 100% crops in the historical qualification report. The runner applies explicit masks and guides to the occluded crops and keeps the clean crops for measurement. Quanta 6.2.0 and the candidate produce identical pixels with Remove v2 in both replays. [Original qualification](../3.3.0/README.md)

The scratch and spot rows use controlled defects added to the clean jetty, rocks and simulated knit crops. Each method gets the same mask and the supplied clone offset. The two spot cases replay the same three locations across both scenes. The blemish is a feathered local exposure shift in intact knit. [Runner](controlled.py) · [Measurements and pixel digests](controlled.json)

| Case | Occluded RGB MAE | 6.2 Clone | 6.2 Remove v2 | Candidate Repair | Candidate gradient RMS vs clean |
| --- | ---: | ---: | ---: | ---: | ---: |
| Wide beam | 135.68 | | 9.55 | | 104.8% with Remove |
| Wide zipper | 49.61 | | 8.38 | | 101.7% with Remove |
| Scratch across jetty and horizon | 129.25 | 7.43 | 6.79 | 5.01 | 85.5% |
| Scratch across rocks | 96.71 | 76.16 | 49.60 | 37.67 | 114.8% |
| Scratch across knit stripe | 86.07 | 8.45 | 7.19 | 12.43 | 108.3% |
| Repeated spots on jetty | 167.53 | 9.09 | 8.87 | 9.03 | 64.6% |
| Repeated spots on knit | 35.51 | 15.89 | 5.96 | 13.42 | 134.2% |
| Tone-only knit blemish | 3.94 | | | 0.06 with Exposure | 100.1% |

MAE is mean absolute 8-bit sRGB channel error inside the target. Gradient RMS measures adjacent-pixel differences with both pixels inside the target. Repair reduces the jetty and rock scratch errors, with some shallow distortion remaining across the rocks. Remove retains the repeated knit pattern more closely in these tests and remains the stronger choice when matching that pattern matters. The sampled exposure correction preserves the knit detail across the feathered blemish.

All controlled repairs preserved every pixel outside the supplied masks. Native previews and PNG exports matched in pixel digest and decoded RGB. The CLI and MCP conformance test also checks an exact region crossing a repaired scratch, clean step-edge colors and preservation of partial alpha. [Conformance](../../../../tests/conformance/tests/retouch.rs)

## Reproduce

Run from the checkout with Python 3.11+, Pillow 10.1+ and NumPy. The baseline for the published measurements is the Linux x86_64 6.2.0 release archive with SHA-256 `24df5750ff45cae42e82a3e577b419e5b1892d9b9d0605106f515f41a1a33909`. [Release](https://github.com/cyruscook/quanta/releases/tag/v6.2.0)

```sh
cargo build --release --locked -p quanta-cli
python3 benchmarks/agentic-drive/runs/fine-retouch/pool.py /path/to/quanta-6.2.0/quanta target/release/quanta /tmp/pool-retouch
python3 benchmarks/agentic-drive/runs/fine-retouch/controlled.py /path/to/quanta-6.2.0/quanta target/release/quanta /tmp/controlled-retouch
```
