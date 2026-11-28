# photo-02 edit recipe

**Source** `photo-02-source.jpg`  
**Reference output** `photo-02-out.jpg`

Start with `photo-02-source.jpg`. The target keeps the full image height, cuts away the left film-burn strip and some adjacent scenery, cleans scan marks, and adds contrast and a slightly greener cyan to the pool. Keep the original grain, cloud shapes, and faint pink light leak at the upper right.

## Crop

- Crop the 2740 × 1830 source to **2440 × 1830 (4:3)** using source bounding box **(299, 0, 2739, 1830)**, with right and bottom bounds exclusive. In Photoshop-style terms, cut 299 px from the left and 1 px from the right. Use the source orientation as displayed.
- Keep the native pixel scale. Registration of multiple patches across the image gives a consistent horizontal translation of 299 px and vertical translation of 0 px. Leave rotation, perspective and lens geometry alone.
- All coordinates below refer to the cropped image, with the origin at the upper left. Add 299 to x to locate the corresponding feature before cropping.

## Heal film and scan marks

At 100–200%, use a small healing brush or clone from neighboring cloud with similar brightness and texture. Follow each filament in short strokes and heal adjacent specks separately. The boxes locate marks for inspection, so use the visible defect within each box to define the brush stroke.

| Where | Approximate cropped x, y |
|---|---|
| Tiny mark along top-left edge | x 0–40, y 0–9 |
| Long thin curl in upper-left cloud | x 151–194, y 119–204 |
| Short upper-left scratch | x 43–103, y 271–300 |
| Small zigzag left of center | x 487–552, y 508–536 |
| Large looping filament and nearby specks | x 728–844, y 445–571 |
| Short dash above the loop | x 851–895, y 308–321 |
| Isolated central and right-center pin marks | around (1448,386), (1420,787), (1865,199), and (1895,370) |
| Upper-right fleck and curls | x 2067–2086, y 70–95 and x 2063–2124, y 276–325 |
| Three curls near right edge | x 2317–2340, y 40–78; x 2276–2331, y 120–139; x 2307–2346, y 239–306 |
| Small defect crossing surf at right | inspect x 2140–2240, y 970–1020 and heal along the foam |
| Pin speck on pool near bottom right | around (1984,1688) |

Preserve the two beachgoers, the real surf and water texture, and the pavement cracks. Match the grain of the surrounding cloud after each repair.

## Tone and color

Apply a pronounced contrast curve with a low black point, lifted upper midtones and a soft highlight shoulder. A practical starting point for an RGB point curve on an 8-bit perceptual scale is the following. These are approximate input and output pairs inferred from registered patches, so judge the result against the sample values below.

`0→0, 24→2, 35→10, 45→20, 60→41, 75→62, 90→83, 105→100, 120→119, 135→136, 150→154, 170→177, 195→203, 215→222, 230→235, 245→244, 255→255`

- Keep cloud color nearly neutral through the center. Lighten the clouds by around 5–7 code values in RGB, with slightly more green in the cooler right sky. Keep the warm color in the beach and foreground pavement.
- Give the pool's cyan and blue midtones more green relative to red and blue. Start with a cyan/blue color-range adjustment. In the darker lower right, after the main tone curve, try about −4 to −8 red, +1 to +4 green and −5 to −9 blue on the 8-bit scale, feathered into the rest of the pool. Back off toward the brighter left and keep it off the pavement. If a color-range adjustment gets the patch values right on both sides, it can serve on its own.
- Add modest local contrast to the shoreline, rock wall and pavement to bring out their textures. As a starting point, try a clarity adjustment around +10 to +15 over those surfaces and the pool, with a feathered transition out of the sky. The finished cloud grain is slightly softer than the source in several clean patches. Use light luminance smoothing only if the curve or detail adjustment makes the sky coarser. Keep the visible film grain throughout.

## Validate

Check the full-size crop overlay first. The pool-wall opening, twin tall trees, and diagonal pavement edge should align without scaling. Inspect healed areas at 100% for repeated patterns and paint-like smudges. Export at 2440 × 1830 as a high-quality JPEG. The following values are rounded means over roughly 60 × 60 px in the aligned source and target, in 8-bit RGB, and are useful as practical tone checks.

| Patch center | Original RGB | Target RGB |
|---|---|---|
| Central cloud (1000, 410) | 228, 225, 226 | 233, 231, 232 |
| Right sky (2100, 500) | 206, 211, 221 | 212, 218, 228 |
| Trees (600, 800) | 86, 98, 98 | 77, 88, 87 |
| Sand (50, 961) | 209, 182, 162 | 219, 190, 171 |
| Surf foam (2000, 1030) | 218, 222, 227 | 222, 227, 232 |
| Left pool (400, 1280) | 157, 175, 182 | 162, 182, 185 |
| Right pool (2100, 1450) | 104, 141, 166 | 96, 142, 161 |
| Pavement (400, 1630) | 174, 149, 138 | 182, 154, 143 |
