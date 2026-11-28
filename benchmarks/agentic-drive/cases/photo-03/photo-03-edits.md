# photo-03

**Source** `photo-03-source.jpg`  
**Reference output** `photo-03-out.jpg`

The edited view keeps the sun glow, gold mist and layered ridges in the same positions. The main changes are a hard black point that silhouettes the foreground, more cyan in the blue sky and distant dark ridges, and warmer gold in the bright cloud bank.

## Framing

The source is 2740 × 1830 and the target is 2739 × 1826. Crop the source to the zero-based, half-open rectangle `[0, 0, 2739, 1826]`, removing one pixel on the right and four at the bottom. Keep 1:1 pixel scale and the source orientation. Patch correlations around both top corners, the horizon and the surviving lower terrain align at a shift of (0, 0). No rotation, perspective correction or resize is needed. The cloud horizon crosses near y=790.

## Tone and color

1. Start with a strong shadow-only contrast curve. On the mountains, approximate the following 8-bit luma mapping as a starting point, using smooth interpolation and blending to identity above 160. Here luma is 0.213R + 0.715G + 0.072B on the gamma-coded image.

   | Source luma | 0–36 | 42 | 53 | 63 | 69 | 81 | 95 | 108 | 125 | 160 |
   | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
   | Edited luma | 0 | 4 | 17 | 24 | 32 | 53 | 86 | 101 | 117 | 156 |

   Treat these as terrain anchors, since a universal curve through them would darken the sky too much. Keep the transition into black steep but continuous. Suppress residual foreground texture with a feathered, shadow-limited burn if needed. The lower slopes need several extra luma points of darkening as they approach the foreground. From about 85% of the height downward the target is black across the full width. Around y=1420–1530, let the underlying slopes and ridge silhouettes determine where the remaining texture disappears. The black right-hand peak begins along the existing skyline and joins that foreground. Keep the distant central valley and successive ridge boundaries visible.
2. Push the cool colors toward saturated teal. In the sky, the biggest measured change is a reduction in red where green and blue already dominate, while green usually stays within about 3 levels of its input. Use a cool-color range or a masked channel mixer, then tune against the samples below. For source R around 70–80 with G around 130–135 and B around 150, subtract roughly 55–72 red levels. At R around 120–150 in less saturated cyan, the red reduction drops to roughly 8–23 levels. Preserve the soft falloff of the sun glow. The cool upper sky keeps its blue, while the lower sky is slightly greener. For example, source blue around 147 can finish around 136 near the right horizon.
3. Keep the light pink-peach glow near the top center and make the cloud band below the horizon a warmer gold. Use a soft bright-color mask for the cloud band, retaining the ridge outlines. In the brighter mist, add approximately 0–9 red levels and subtract 2–5 green and 14–21 blue levels. Reduce blue downward through the haze rather than warming the whole sky uniformly. The top-center glow has much less blue loss and gains about 7–8 red levels.
4. Give the shaded middle ridges their color with a shadow-range adjustment. Leave greener teal in the left and center slopes and keep the darker right-hand midground a cool blue. The blackest foreground should be neutral black. Allow most of the apparent foreground cleanup to come from the clipped blacks. Grain and cloud texture remain visible in the brighter areas.

## Validation

Use 30 × 30 pixel averages centered at these coordinates, measured after the crop. Values are approximate 8-bit RGB.

| Location (x, y) | Source | Target |
| --- | --- | --- |
| Upper sun glow (780, 130) | 221, 205, 196 | 229, 202, 195 |
| Cyan sky (1550, 130) | 81, 133, 151 | 22, 132, 154 |
| Upper right sky (2590, 130) | 15, 98, 127 | 1, 95, 125 |
| Sky above right horizon (2590, 650) | 100, 141, 147 | 70, 137, 136 |
| Gold mist (1550, 800) | 230, 211, 189 | 236, 208, 168 |
| Bright cloud bank (780, 842) | 238, 226, 208 | 237, 223, 194 |
| Distant central valley (1550, 1000) | 165, 169, 159 | 159, 168, 153 |
| Left layered slope (400, 1130) | 65, 82, 82 | 36, 57, 49 |
| Right midground ridge (1950, 1130) | 27, 52, 63 | 1, 20, 31 |
| Foreground (780, 1650) | 26, 29, 30 | 0, 0, 0 |

About 27.1% of the target is exactly RGB (0, 0, 0), with 37.4% at luma 30 or below. The median luma is about 93, down from 100, while the 75th percentile stays near 171 and the 95th changes from 213 to 211. Compare the ridge separation and the subtle sun glow at fit-to-screen size before checking the crop and residual texture at 100%. The curve and masks are reconstruction estimates from the two rendered images.
