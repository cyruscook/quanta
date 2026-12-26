# Coordinates, geometry, and lens correction

Quanta uses continuous pixel coordinates with the origin at the upper-left edge. The first pixel center is `(0.5, 0.5)`. Rectangle lower bounds are inclusive and upper bounds are exclusive. A render region crops the completed output grid. The frame returned for a region uses coordinates local to that region.

## Geometry operations

| Type and version | Parameters and behavior |
| --- | --- |
| `crop` v1 | `x`, `y`, `width`, `height` are integers on the incoming full-resolution canvas. |
| `rotate` v1 | `degrees` is a clockwise quarter turn. The canvas fits the result exactly. |
| `rotate` v2 | `degrees` lies between −360 and +360. `canvas` defaults to `expand`, or can be `keep`. Rotation is clockwise about the canvas center. Expansion rounds each bounding-box span up and centers the result. |
| `flip` v1 | `axis` is `horizontal` or `vertical`. |
| `straighten` v1 | Clockwise `degrees` between −45 and +45, keeping the incoming canvas dimensions. |
| `perspective` v1 | Four source corners in clockwise order, starting at top-left. Supply the `top_left_x`, `top_left_y`, `top_right_x`, `top_right_y`, `bottom_right_x`, `bottom_right_y`, `bottom_left_x`, and `bottom_left_y` parameters as fractions of the incoming width and height. The four corners map to the output rectangle. Optional integer `width` and `height` select its dimensions. A zero dimension uses the corresponding incoming dimension. |

EXIF orientation is applied once as the first geometry step. Lens distortion precedes the user geometry operations, which execute in recipe order. Arbitrary rotation, projective correction, and radial correction use stepwise bilinear sampling with straight alpha. A mapped position inside the preceding canvas clamps its sample footprint to that canvas. A position outside it yields transparent black. Quanta crops exact regions after resizing and sharpening. Perspective rejects crossed, degenerate, or ill-conditioned quadrilaterals before committing the candidate.

## Lens calibration

Use `describe` to list the pinned Lensfun profiles in `lens_profiles`. Each entry identifies the lens, calibrated crop factor and aspect ratio, measurement ranges, source and SHA-256 digest. Select the profile explicitly for an image from that lens and a sensor with matching crop factor and full-frame aspect. Supply `focal_length_mm` to version 2 of each lens operation. For vignetting, also supply `aperture`. Provide `focus_distance_m` when available. It defaults to the farthest measured distance. The engine clamps to the measured endpoints and interpolates linearly in focal length, f-number and reciprocal focus distance. Each recipe embeds the selected profile digest and replay verifies it.

Use `profile: "manual"` for an unprofiled lens. Manual coefficients default to zero. In the expressions below, *r* is radial distance divided by the center-to-corner distance, and *s* is `strength` between 0 and 1.

| Version 2 operation | Manual coefficients and behavior |
| --- | --- |
| `lens_distortion` | `k1`, `k2`, `k3`. A point at radius *r* samples the captured image at radius `r × (1 + s × (k1 × r + k2 × r² + k3 × r³))`. The optical axis stays fixed and uncovered canvas pixels are transparent. |
| `lens_vignette` | `k1`, `k2`, `k3`. Transmission is `1 + k1 × r² + k2 × r⁴ + k3 × r⁶`. The gain blends from unity to reciprocal transmission before light edits on the decoded linear RGB signal. |
| `lens_chromatic_aberration` | `red_k0`, `red_k1`, `red_k2`, and their `blue_*` counterparts. Sample each channel at radius `r × (1 + s × (k0 + k1 × r + k2 × r²))` on the native source. Green and alpha stay at their input positions. |

Version 1 still uses the original Canon EF-S 17–55mm calibration at 17 mm, f/2.8, 10 m and crop factor 1.622. It is listed separately under `lens_calibrations`. [Original calibration fixture](../tests/fixtures/geometry/README.md)

After lateral alignment, use `defringe` for residual purple or green edge fringes and `chroma_moire` for repeated false color. Both operate in source pixels before light and geometry edits, keep luminance and alpha, and accept a spatial mask. Inspect the affected area at native resolution. Use the smallest effective radius to preserve nearby color boundaries and adjust `strength` on the candidate before saving.

## Mapping points and masks

An orthogonal frame has a `source_to_frame` affine array using `x′ = ax + by + c` and `y′ = dx + ey + f`. A warped frame has a versioned `geometry` map with each step's input and output dimensions and affine, projective, or radial transform. These are two representations of the same contract. The renderer rejects an unknown map version, a singular map, or an observation point without a unique source point. The error identifies the frame or affected mask. Coordinates in the transparent padding of an expanded rotation have no source point, even where a bilinear footprint overlaps the image edge.

A procedural mask stores its geometry in the observation frame and evaluates coverage by projecting each source point into that frame. Brush radius and the feather radius for brushes, polygons, ellipses and rectangles are in continuous pixels of the recorded observation frame. Feather transitions linearly over one radius to either side of the shape boundary. Along warped shapes, the same feather distance can occupy different distances on the source grid. A later crop or resize uses the intersecting source coverage. Luminance-range feather uses linear luminance units and the named developed working revision. Mask composition applies maximum for union, minimum for intersection, and `A × (1 − B)` for subtraction.

A linear `gradient` runs from zero coverage at `start` to full coverage at `end`, clamped on both sides. Its endpoints are distinct `[x, y]` points in the observation frame. Both bounds are inclusive on each axis (`0 ≤ x ≤ width` and `0 ≤ y ≤ height`). Both endpoints must map to the source. For a 600 × 800 frame, `[300, 800]` and `[300, 0]` define a gradient from the bottom edge to the top edge.

For an off-center vignette in that frame, create a `mask` with this `geometry` object.

```json
{"type":"radial_gradient","version":1,"center":[260,330],"radii":[330,430],"rotation_degrees":15,"feather":0.7}
```

The center must map to the source. The outer radii can extend beyond the image. Rotation is clockwise. The inner 30% of each radius has full coverage and the remaining 70% fades smoothly to zero. With zero feather the boundary is included. To darken the outside, use the returned ID in a second mask and attach the result to a negative exposure.

```json
{"type":"adjust","version":1,"mask":"RADIAL_ID","invert":true,"opacity":0.6}
```

`adjust` works on any retained selection, including a combined or segmented mask. It first softens coverage with an optional `feather` of 0–256 full-resolution source pixels. Three box filters approximate a Gaussian with that total support radius on each axis, extending image-edge samples. Use `refine` first when an edge should follow hair or other image detail. Next, `invert` selects the complement and `opacity` scales the result. The example gives the center zero coverage and the perimeter at most 60%. Defaults preserve the input. Check a `coverage` render for spill and an `overlay` for placement before applying.

If a frame or mask is incompatible, render a fresh frame of the target revision. Use a compatible recorded map to project known source points into the fresh frame, or reselect geometry from the fresh preview. Construct a new mask with `mask`, inspect its `coverage` or `overlay` render, and use its ID in a new candidate revision. For segmentation, prompt the fresh frame with a new idempotency key and select its materialized mask. The earlier revision and mask remain available for inspection and replay.
