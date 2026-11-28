# RAW view qualification

This manual comparison develops a fresh document from each source in Quanta 1.0.1 and 2.0.0. Each pair uses the same untouched baseline or the same +1.25 EV exposure operation. The older RAW baseline clips each display channel. The new `raw-sdr-v1` baseline uses a luminance shoulder and fits out-of-gamut colors toward an equal-luminance neutral. The lift deliberately pushes bright values past display white.

## Inputs

| Case | Source and what to inspect |
| --- | --- |
| Canon 5D III | Camera capture in an Adobe linear DNG. Inspect the lit counter and warm wall. |
| Canon 7D | Camera CR2. Inspect the paper, wood grain and specular reflections. |
| Raspberry Pi HQ | Camera capture in a PyDNG file. Inspect the bright yellow and red chart patches. |
| Collins portrait | Public-domain NASA photograph encoded as the checked-in reference Bayer DNG. Inspect skin and bright background. |
| Face and bright sky | Lav Varshney’s CC0 grayscale photograph of a cameraman. Inspect shadowed facial detail against a bright sky. |
| Earthrise clouds | Public-domain NASA photograph by William Anders. Inspect the cloud bands inside the bright disk. |
| Glazed saucer | Rachel Michetti / Pikolo Espresso Bar CC0 photograph. Inspect the saturated red ceramic against specular reflections. |

The three camera files and the Collins portrait have pinned provenance in the [RAW corpus manifest](../../tests/fixtures/raw/manifest.json). The three additional photographs use the original files pinned in the [held-out photograph manifest](../../tests/fixtures/segmentation-held-out/manifest.json). The script inverts their sRGB encoding, scales linear light by 0.92, and packs a 16-bit linear RGB reference DNG with fixed black levels, white levels and white-balance metadata. This places known photographic detail below working white at baseline, where exposure can raise it above display white. These controlled inputs exercise the view with existing photographic detail. The bright-sky face case is grayscale, and the reference DNG conversions inherit the source images’ prior tone mapping, clipping and quantization.

## Observations

[Full-frame contact sheet](contact-sheet.jpg) · [Enlarged measurement crops](detail-sheet.jpg) · [Measurements and render digests](measurements.json)

The untouched developments looked broadly similar. All seven lifted frames had some white clipping in 1.0.1 and zero pixels with all three RGB channels at 255 in 2.0.0.

| +1.25 EV comparison | 1.0.1 | 2.0.0 |
| --- | ---: | ---: |
| Bright-sky crop, all-white pixels | 100% | 0% |
| Earthrise cloud crop, all-white pixels | 60.17% | 0% |
| Raspberry Pi chart frame, all-white pixels | 12.05% | 0% |
| Glazed saucer crop, mean adjacent luma difference | 1.27 | 2.22 |

- The grayscale face retains cheek and eyebrow detail under the lift. The sky crop is fully white in 1.0.1. In 2.0.0 it has a subtle 245–247 code-value spread between the 5th and 95th percentiles.
- Cloud bands are distinguishable inside the brightest part of Earthrise. Across the 429 crop pixels previously rendered pure white, the new 5th–95th percentile luma range is 246.12–249.94. Mean adjacent luma difference over neighboring pairs in that region is 0.58 code values, up from zero. The bright sky and cloud crops show the strongest distinction when viewed at the enlarged crop scale.
- The red glaze remains red-orange and retains more local variation. In its crop the share of pixels with a channel at 255 rises from 64.76% to 71.06%. Gamut fitting also softens saturation in the espresso crema, furniture highlights and several Raspberry Pi patches. The mean yellow-patch RGB moves from `[255, 255, 214]` to `[255, 252, 246]` and looks nearly white under this lift.
- The Canon 5D III counter, Canon 7D paper and Canon 7D wood crops retain visible texture. Mean adjacent luma differences rise from 4.41 to 4.84, 9.35 to 9.94 and 5.41 to 5.87 code values, respectively.

## Reproduce

Run from the root of a Quanta checkout with Python 3.11+ and both Quanta CLI binaries available. The recorded 1.x baseline used the published Linux 1.0.1 CLI for the three camera captures and the Collins portrait. The three controlled references used Quanta 1.0.1 built from `e6830b02d5f9f345fd3388f733a9d2f90591aecc`. Both pin renderer 1.0.0.

```sh
python -m pip install numpy==2.3.5 Pillow==13.0.0
python tests/fixtures/raw/fetch_large.py ./work/raw-cache
python benchmarks/raw-view/review.py \
  /path/to/quanta-1.0.1 /path/to/quanta-2.0.0 ./work/raw-review \
  --raw-cache ./work/raw-cache
```

The script creates the output directory and checks asset digests against the manifests before use. It saves the RGB8 sRGB PNGs with long edge 720, the generated DNGs, the Quanta documents, and the two JPEG review sheets. The detail sheet enlarges the fixed measurement crops by nearest-neighbor sampling. The metrics use the full PNGs before making the sheets.

For each frame and crop, the JSON records the percentage of pixels with RGB all 255, the percentage with any channel at 255, mean RGB, and the 5th and 95th percentiles of weighted sRGB code-space luma. The neighbor delta averages absolute horizontal and vertical code-space luma differences as a local contrast proxy. The paired statistic selects pixels that the older renderer mapped to all-white at +1.25 EV and measures candidate luma variation across the same pixels and their eligible horizontal and vertical neighbor pairs. A channel at code 255 can be on the fitted gamut boundary in the new view. Lower all-white coverage and nonzero local contrast in an otherwise flat bright region give more direct evidence of distinguishable detail. The PNG measurements describe SDR delivery at the sampled size. Source sensor clipping, calibrated hue accuracy, aesthetic preference and native-size detail require their own evidence.
