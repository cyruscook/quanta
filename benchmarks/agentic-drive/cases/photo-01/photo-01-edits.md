# photo-01

**Source** `photo-01-source.jpg`  
**Reference output** `photo-01-out.jpg`

## Geometry

1. Rotate the stored 2740 × 1830 source raster **90° counterclockwise** into an upright 1830 × 2740 portrait. The beach should be on the left, the sea on the right, and the lawn at the bottom.
2. Crop the upright image to `(left=0, top=79, right=1830, bottom=2519)` using zero-based, exclusive right and bottom bounds. Keep all columns, remove 79 px from the top and 221 px from the bottom, and export at **1830 × 2440** (3:4) without resampling. This removes the white lawn chair. Matched image detail registers at effectively unit scale and zero additional rotation.

## Tone and color

- Build a pronounced contrast curve. Lower the black point until deep shrub and tree shadows approach RGB 0–3, and darken the low and middle tones of the lawn and hedge. Brighten the upper midtones and ease into a shoulder in the sky and surf. Maintain the source's texture in the turf, surf, and foliage.
- Give the bright haze and water a creamy warm cast, with red highest, green next, and restrained blue. Keep the upper-left blue-sky patch cooler and brighter. Keep the beach luminous and golden, dropping its blue channel relative to source. Deepen the turf into olive green, with a larger reduction in green than a plain RGB contrast curve would produce. The sunny shore and shadowed foreground already separate well by input color and luminance.
- For a simple starting point, apply piecewise-linear independent RGB curves to 8-bit sRGB values using the first two columns below. Each output triple gives the new red, green and blue values when that respective input channel equals the knot. The last three columns give an optional, measured color correction for a closer programmable replay.

| Input knot | Independent curve R/G/B | Offset A | Red−green weight D | Blue−green weight E |
|---:|:---|:---|:---|:---|
| 0 | 0/0/0 | 2.85/1.42/−0.20 | 12.56/−11.31/−2.75 | −7.77/−11.40/−2.56 |
| 20 | 1/1/3 | −0.86/−0.21/−2.10 | −20.02/6.72/0.26 | 10.34/9.43/−4.61 |
| 40 | 16/13/19 | −10.98/−7.96/−11.85 | −15.82/14.30/6.75 | −4.78/−2.47/−18.73 |
| 65 | 43/36/41 | −6.45/1.24/−11.36 | −8.98/13.94/6.74 | −4.48/−2.09/−18.11 |
| 100 | 85/71/81 | 4.72/18.61/−5.38 | −3.30/14.93/5.05 | 4.81/13.25/−6.32 |
| 150 | 153/143/140 | 4.08/3.64/−15.74 | 20.84/21.38/31.70 | 6.54/12.32/−10.44 |
| 190 | 197/198/183 | 0.80/1.47/7.79 | 9.27/13.01/−12.57 | 2.15/15.07/15.39 |
| 220 | 236/230/222 | −1.78/3.88/8.60 | 15.13/2.56/−13.10 | 4.55/22.05/14.54 |
| 235 | 248/247/240 | 0.76/−0.07/2.20 | 0.50/−19.10/−35.16 | −3.25/31.43/26.68 |
| 245 | 253/252/245 | 0.11/0.52/0.19 | 14.31/−39.29/−41.27 | −9.35/21.16/35.94 |
| 255 | 255/254/248 | −2.37/−2.59/−3.45 | 1.83/−1.54/7.34 | −0.74/3.66/−2.75 |

For the closer replay, compute `L=(R+2G+B)/4` from the original cropped pixel. Linearly interpolate the three RGB coefficient vectors A, D and E at L. Add `A + D*((R-G)/50) + E*((B-G)/50)` to the independently curved RGB result, then clip to 0–255. This global approximation averaged roughly **2.2 RGB levels per channel** of absolute error on an aligned every-fourth-pixel grid, versus 3.7 for the independent curves alone and 11.7 for the aligned source.

## Local finishing and checks

The global color fit accounts for most of the visible changes. For closer matching, use a broad feathered correction over the distant coast near output `(370,1190)` to add about 3 red and green levels after the programmable correction. Darken the middle and right nearshore water around `(1000,1670)` by about 1–2 levels per channel if needed. Keep those corrections subtle and avoid hard masks or halos. The paired images retain similar fine texture, so start with sharpening and denoising at zero and preserve the existing grain. Export a high-quality sRGB JPEG.

Check the framing at the left beach, rocky point, right-side tree, and curving foreground hedge. Compare 39 × 39 patch medians centered at these output coordinates, measured as 8-bit RGB:

| Region | Output center x,y | Aligned source RGB | Target RGB |
|---|---:|---:|---:|
| Cool upper-left sky | 95,130 | 213,212,221 | 229,230,237 |
| Pale upper sky | 905,330 | 236,236,238 | 248,249,244 |
| Horizon haze | 895,975 | 246,245,243 | 254,251,242 |
| Distant shoreline | 370,1190 | 235,225,222 | 252,237,224 |
| Sunlit beach | 145,1510 | 236,210,187 | 255,219,177 |
| Bright foam | 950,1510 | 242,238,235 | 253,244,235 |
| Nearshore water | 1000,1670 | 239,235,232 | 250,242,231 |
| Hedge | 930,1950 | 56,57,30 | 30,26,9 |
| Lawn | 1230,2230 | 83,105,50 | 66,76,26 |
| Deep shrub shadow | 1600,2025 | 23,20,13 | 1,1,0 |
