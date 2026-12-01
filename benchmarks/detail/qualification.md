# Detail and noise qualification

The review uses 384 × 250 crops at one output pixel per source pixel. Each candidate branches from the same baseline. The PNG sheets show the delivered 8-bit sRGB result.

| Crop | Observations |
| --- | --- |
| [Skin and eyelashes](skin.png) | Denoising reduces cheek speckling and leaves individual eyelashes and pores distinguishable. Cheek adjacent-pixel luma RMS falls from 4.10 to 3.81 while the eye crop's 5th-to-95th-percentile luma spread changes from 178.16 to 177.69. Texture at +0.65 makes pores more prominent and also accentuates the existing grain. Local contrast at −0.5 slightly softens uneven cheek and nose shading, with pores and lashes still visible. Cheek 16-pixel RMS falls from 15.55 to 14.36 and adjacent-pixel RMS moves from 4.10 to 4.27. |
| [Flight suit fabric](fabric.png) | Texture makes the weave more pronounced and raises adjacent-pixel luma RMS from 13.01 to 13.46. The broad control brings out fabric folds and raises 16-pixel luma RMS from 45.23 to 45.81, with adjacent-pixel RMS at 13.09. |
| [Coastal foliage](foliage.png) | Texture emphasizes fine leaves and twigs around the dark center. Local contrast has a stronger effect on broad leaf masses and shaded areas. Adjacency RMS moves from 27.94 to 28.32 with texture. The 16-pixel RMS moves from 56.39 to 57.69 with local contrast. |
| [Stone against sky](skyline.png) | Local contrast increases separation in the facade while the roofline remains clearly defined. At +0.65 the stone's 16-pixel RMS rises from 58.02 to 58.96 and mean luma in the narrow sky strip above the roof increases by 0.34 code values. At +1 nearby clouds brighten slightly and the same strip shifts by 0.50 code values. No distinct light or dark rim was visible in this crop. |
| [Grain in a deep shadow](shadow.png) | Chroma-only denoising reduces red and blue speckling while leaving adjacent-pixel luma RMS near 9.67. A wider luma cutoff at 0.07 reduces that RMS to 6.38 and leaves the pale diagonal boundary visible. Grain remains apparent. The combined settings raise the blue-minus-luma RMS despite the lower luma RMS. |

The first two photographs are crops of the NASA public-domain official portrait of Eileen M. Collins, image `S99-00858`. The foliage, facade, and shadow crops use the `photo-01`, `photo-04`, and `photo-05` originals. These sources include prior processing and JPEG quantization. The shadow case contains scan grain and color mottling. [NASA portrait](https://images-assets.nasa.gov/image/S99-00858/S99-00858~orig.jpg) · [Agentic drive benchmark sources](../agentic-drive/cases)

## Reproduce

Run with a built Quanta CLI and Python 3.11+ with Pillow 13.0.0 and NumPy 2.3.5. The script decodes the original photographs with Pillow, saves a lossless PNG of each crop with 40 pixels of surrounding context and preserves embedded ICC data. The extra pixels cover the largest radius of 31, so the comparison retains its original neighborhoods. It exports only the requested interior through Quanta, without resizing. [Review script](review.py)

```sh
python benchmarks/detail/review.py /path/to/quanta /path/to/review-output
```

The metrics are calculated on the pixels shown in the sheets. RMS is the root mean square of horizontal and vertical differences at the indicated spacing. Luma is the weighted Rec.709 sum in sRGB code values. The flat shadow statistics exclude the pale diagonal edge. Source digests, original crop coordinates, and measurements are recorded together. [Measurements](measurements.json)
