# photo-05

**Source** `photo-05-source.jpg`  
**Reference output** `photo-05-out.jpg`

The output is an upright square centered on the hanging planter. It retains the safety sign on the right and the alley on the left. The edit deepens the black wall and ground shadows, raises the planter and other light surfaces, and makes the foliage and warning lamps stand out.

## Orientation and crop

Rotate the stored 2740 × 1830 source raster 90° counterclockwise. On the resulting 1830 × 2740 upright raster, crop to the zero-based, half-open box `[0, 813, 1830, 2643]`. This keeps all columns and removes 813 rows from the top and 97 from the bottom. The equivalent crop before rotation is `[97, 0, 1927, 1830]`. Keep 1:1 pixel scale. Correlation of matched patches across the frame consistently gives the same crop offset. No additional rotation, perspective correction or resampling is needed. The topmost large red lamp in the source is outside this crop. The planter hook is near (815, 675) in the square.

## Tone and color

1. Use a strong S-curve, with a much lower black point and a bright highlight shoulder. As starting anchors, the table gives the observed median output luma for 9 × 9 patches grouped by source luma across the square. Use smooth interpolation. Luma here is 0.213R + 0.715G + 0.072B on gamma-coded 8-bit RGB. Apply the curve mostly to brightness so colors retain separation, then tune as described below.

   | Source luma | 30 | 40 | 50 | 60 | 70 | 80 | 95 | 115 | 135 | 155 | 175 | 195 | 215 | 235 |
   | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
   | Output luma | ~0 | 4 | 11 | 32 | 49 | 67 | 89 | 120 | 155 | 182 | 212 | 227 | 232 | 255 |

2. Rebalance the curve across the frame with a broad, soft edge burn if needed. In source-color-matched samples, the midtones around the planter are brighter than similar material near the edges. Near luma 80–105 the left pavement and top-left masonry are typically another 5–12 levels darker than comparable central samples. Near luma 125–145 the outer right side of the sign gains about 7–12 fewer levels than the sign nearer the center. The table already reflects some of this edge attenuation. Use soft, wide falloffs and check the measured points rather than applying that full adjustment on top of the table everywhere. Preserve faint detail in the wall and lower pavement, while the lettering and deepest recesses approach black.
3. Keep the color shift selective. The planter's light rim becomes brighter and remains slightly cool, the foliage becomes richer green/teal, and the lamps and orange safety markings are more luminous. Darken green foliage's red component more than its green and blue. For a leaf patch around RGB (56, 73, 63), aim near (46, 76, 65). Brighter orange/red markings often gain roughly 10–25 in red and 10–15 in green and blue, while the brightest pink lamp can gain around 20–30 in all channels. Preserve the gray-blue sign, keep the darker mortar and wall subdued, and avoid an overall temperature swing.
4. Preserve the source grain and fine chain edges. High-frequency structure still matches the source closely. The steep curve already increases visible grain and edge contrast in the middle tones, so begin with no added sharpening or noise reduction.

## Validation

These are approximate 18 × 18 patch means in gamma-coded 8-bit RGB. Coordinates are measured in the upright square after cropping.

| Location (x, y) | Source | Output |
| --- | --- | --- |
| Upper-left masonry (162, 200) | 93, 107, 100 | 86, 94, 90 |
| Window (668, 289) | 89, 112, 122 | 90, 117, 122 |
| Red lamp (754, 338) | 188, 81, 95 | 207, 110, 121 |
| Back recess (166, 758) | 68, 57, 48 | 36, 29, 24 |
| Left pavement (175, 1080) | 71, 90, 90 | 63, 78, 78 |
| Upper-right wall (1490, 285) | 53, 52, 45 | 14, 14, 12 |
| Foliage (841, 915) | 56, 73, 63 | 46, 76, 65 |
| Planter rim (825, 1160) | 165, 173, 185 | 199, 211, 225 |
| Planter bowl (812, 1270) | 119, 124, 132 | 132, 140, 147 |
| Pale safety sign (1600, 1030) | 122, 141, 161 | 133, 152, 165 |
| Orange sign stripe (1430, 1430) | 133, 63, 50 | 149, 73, 65 |
| White barrier top (610, 1450) | 217, 218, 225 | 245, 247, 250 |

The matched crop's 5th, 25th, 50th, 75th and 95th luma percentiles move from 41, 52, 71, 104 and 148 to about 3, 15, 52, 102 and 171. Check that the planter looks bright and holds its surface texture and that the lamps stay luminous against the darker wall. The curve, masks and color adjustments are estimates from the rendered pair.
