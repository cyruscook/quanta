# Quanta 3.3.0 Remove evaluation

The release CLI repaired a controlled beam painted over the jetty in the repository's coastal photograph and a zipper painted over a synthetic knit fold. The clean pixels were held out of the fill and used for measurement. Both targets used restricted sampling regions. Each case ran with guides and default grain, without guides at default grain, and with guides at zero grain. [Coastal source](../../cases/photo-02/photo-02-source.jpg)

| Full-resolution test | Beam | Zipper |
| --- | ---: | ---: |
| Photograph dimensions | 2740 × 1830 | 1600 × 1100 |
| Repair mask dimensions | 56 × 430 | 78 × 800 |
| Mean absolute 8-bit RGB error inside mask, occluded | 135.68 | 49.61 |
| Mean absolute error, unguided repair | 10.36 | 8.53 |
| Mean absolute error, guided repair | 9.46 | 7.90 |
| Median displacement of each of two measured guided edges | 1 / 1 px | 0 / 0 px |
| Repaired texture gradient RMS relative to the clean region, default grain | 99% | 102% |
| Repaired texture gradient RMS relative to the clean region, zero grain | 39% | 60% |

Across all six repairs, native preview and PNG export matched in both rendered pixel digest and decoded RGB. All pixels outside each target matched the occluded input exactly. The full-resolution crops show a small rock discontinuity near the horizon and a faint seam in the knit. The occlusions are stand-ins for a beam and a zipper pull.

![Full-resolution crops comparing the occluded image, the guided repair and the held-out reference for the photographic jetty and simulated knit.](remove.png)
