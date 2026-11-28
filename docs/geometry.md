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

The installed profile `canon-efs-17-55-17-f28-10m-v1` is for the Canon EF-S 17–55mm f/2.8 IS USM at 17 mm, f/2.8, 10 m, and crop factor 1.622 on a full-sensor 3:2 image. The caller explicitly selects this profile and determines whether those conditions match the photograph. Discovery exposes its settings, source and SHA-256 under `lens_calibrations`. The recipe and render receipt pin that digest. The engine verifies the installed profile before replay.

| Operation | Stage and calibrated behavior |
| --- | --- |
| `lens_vignette` v1 | Scene-linear or RAW working RGB, before light edits. On the native source grid, divide by the PA falloff polynomial, whose radial unit is the distance from sensor center to corner. |
| `lens_chromatic_aberration` v1 | Native source grid, before light edits. Sample red and blue from their respective Poly3 radial positions. Green and alpha stay at the input position. The radial unit is the shorter sensor half-edge. |
| `lens_distortion` v1 | Spatial projection to the full oriented canvas. Use the focal-length-preserving PTLens polynomial. The optical axis remains fixed and uncovered output is transparent. |

Each operation accepts the required `profile` and an optional `strength` from 0 to 1, defaulting to 1. Zero strength gives identical pixels to an uncorrected image. `lens_vignette` blends the calibrated gain with 1. `lens_chromatic_aberration` and `lens_distortion` blend the calibrated sample displacement with zero. The currently qualified matrix covers one explicit calibration, without focal length, aperture, distance, or sensor-size interpolation. The checked-in synthetic linear RGB16 chart verifies against the Lensfun reference implementation. [Fixture provenance](../tests/fixtures/geometry/README.md)

## Mapping points and masks

An orthogonal frame has a `source_to_frame` affine array using `x′ = ax + by + c` and `y′ = dx + ey + f`. A warped frame has a versioned `geometry` map with each step's input and output dimensions and affine, projective, or radial transform. These are two representations of the same contract. The renderer rejects an unknown map version, a singular map, or an observation point without a unique source point. The error identifies the frame or affected mask. Coordinates in the transparent padding of an expanded rotation have no source point, even where a bilinear footprint overlaps the image edge.

A procedural mask stores its geometry in the observation frame and evaluates coverage by projecting each source point into that frame. Brush radius and geometric feather radius are in continuous pixels of the recorded observation frame. Feather transitions linearly over one radius to either side of the shape boundary. Along warped shapes, the same feather distance can occupy different distances on the source grid. A later crop or resize uses the intersecting source coverage. Luminance-range feather uses linear luminance units and the named developed working revision. Mask composition applies maximum for union, minimum for intersection, and `A × (1 − B)` for subtraction.

Gradient endpoints are distinct `[x, y]` points in the observation frame. Both bounds are inclusive on each axis (`0 ≤ x ≤ width` and `0 ≤ y ≤ height`). Both endpoints must map to the source. For a 600 × 800 frame, `[300, 800]` and `[300, 0]` define a gradient from the bottom edge to the top edge.

If a frame or mask is incompatible, render a fresh frame of the target revision. Use a compatible recorded map to project known source points into the fresh frame, or reselect geometry from the fresh preview. Construct a new mask with `mask`, inspect its `coverage` or `overlay` render, and use its ID in a new candidate revision. For segmentation, prompt the fresh frame with a new idempotency key and select its materialized mask. The historical revision and mask remain available for inspection and replay with their required renderer.
