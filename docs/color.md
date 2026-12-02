# Color and delivery

The source fingerprint, decoded interpretation, renderer version, profile and calibration dependencies travel with the recipe. `open` reports the source dimensions before orientation, the selected plane, sample bit depth, transfer, alpha and interpretation basis. `describe` reports the same source interpretation and the verified codec matrix. Image coordinates after orientation use the top-left origin documented by each render frame.

## Source interpretation

Quanta works in D65 sRGB primaries after source interpretation. Renderer 2.0.0 uses linear-light samples for exposure, masked blending, filtering and geometry resampling. An exposure of +1 EV doubles the working RGB values before the output view.

Native RAW and explicit scene-linear RGB16 TIFF use scene-linear values. JPEG and ordinary PNG retain display intent when their transfer is decoded to linear light. With no edits or resizing, encoding that display signal to sRGB retains its original appearance at the same sample precision. JPEG delivery remains lossy. A PNG gamma of 1 describes its sample transfer. To identify an untagged PNG as scene-linear, pass `scene-linear-srgb-v1` to `open`.

Embedded RGB or grayscale ICC in JPEG or PNG takes precedence over a raster fallback. The transform uses relative colorimetric intent and floating-point samples. A supported PNG sRGB chunk supplies sRGB directly. When only gAMA is present, Quanta uses the declared transfer with sRGB primaries and reports that assumption. Untagged JPEG and PNG default to `untagged-srgb-fallback-v1`. Explicit interpretation selectors must agree with embedded transfer and profile constraints. Malformed embedded profiles return an error.

Untagged TIFF requires `srgb-v1` or, for unsigned 16-bit data, the matching `scene-linear-srgb-v1` or `display-linear-srgb-v1` interpretation. Quanta's verified scene-linear and display-linear ICC profiles identify those two signals automatically. Other supported RGB ICC profiles enter display-referred development through a relative-colorimetric transform. The TIFF paths accept single-plane chunky RGB or unassociated RGBA in uncompressed or Deflate strips. Deflate can use the horizontal predictor. Multi-plane photographs, associated alpha and unverified layout or compression combinations return structured errors.

RAW probing selects the supported recording mode from container and decoder metadata. The Canon 7D uses a pinned D65 matrix and the camera's embedded capture calibration. The Raspberry Pi HQ Bayer and Adobe-converted Canon 5D Mark III linear RGB DNGs use their D65 forward matrix, with Bradford adaptation from XYZ D50 to D65. Their active-area selection, sample values, black and white levels and as-shot gains are verified against the camera corpus. New Bayer projects pin edge-aware demosaicing in an editable `demosaic` node. Recipes without that node use the original bilinear development. Linear DNG carries an interleaved sensor RGB plane. A tagged reduced preview is outside the selected DNG photographic plane. [Camera corpus](../tests/fixtures/raw/manifest.json)

## Luminance curve

`luminance_curve` version 1 maps linear Rec.709 luminance through `points`, the same piecewise-linear control points and unit-slope endpoint extensions as `tone_curve`. It scales the three channels by the same ratio of mapped to original luminance, preserving their proportions. For nonpositive or near-zero luminance, it adds the luminance change equally to all three channels. A smoothstep transitions between those behaviors from one to two times `0.000001 * max(1, abs(R), abs(G), abs(B))`. This keeps a black lift finite for black and signed working pixels. The operation preserves alpha and composites using the attached mask in linear RGB.

Use `describe` with `operation` set to `rgb_curves` and `version` set to `1` to inspect the independent red, green, and blue controls. Use the identity curve for any channel you want to keep. A channel curve affects every sample at the edited level, so check neutral areas when correcting a channel cast.

## Selective hue, chroma, and lightness

`hue_grade` version 1 works on D65 linear sRGB using OKLab. Set `center_degrees` to the OKLCh hue angle of the input color. The angle is `atan2(b, a)` in degrees, measured from the positive a axis toward positive b. For reference, linear sRGB red, green and blue primaries have angles of about 29°, 142° and 264°. Centers from −180° to 360° are accepted and stored from 0° inclusive to 360° exclusive. [OKLab reference](https://bottosson.github.io/posts/oklab/)

`width_degrees` is the full angular width, from 1° to 360°. A raised cosine feathers the strength from full at the center to zero at half the width, using the shortest distance around the hue circle. Low chroma reduces the strength independently. Quanta uses `chroma / max(abs(lightness), 0.1)` and a smoothstep between 0.01 and 0.05. Ratios at or below 0.01 receive no adjustment.

`shift_degrees` moves the hue by up to 180° in either direction at full strength. `chroma_factor` scales chroma from 0 to 4 at full strength. The defaults are a 0° center, a 90° width, zero shift and a chroma factor of 1, which leaves pixels unchanged. Positive shifts increase the OKLCh angle. The adjustment holds OKLab lightness and composites using the attached mask in linear RGB. It preserves alpha and retains signed and above-white working values for the output view.

Version 2 adds `lightness_delta`, an additive OKLab lightness change from −1 to 1, defaulting to zero. It also adds `feather_fraction`, the fraction of the distance from the band center to its edge used for the cosine feather. A value of 0.5 gives a full-strength inner half and a smooth outer half. The default of 1 uses the whole half-width, matching version 1. Each band uses the same hue and near-neutral weights for its lightness, hue, and chroma controls.

Use `discover` with `pale_sky_deeper_foliage` for two bands that lift and desaturate the sky while deepening foliage. Tune the centers to the actual colors. Widen the feathers so neighboring bands overlap when the hues need a gradual transition. Bands apply in recipe order. A hue shift in an earlier band can affect which colors match later bands.

## Selective color anchors

Use `describe` with `operation` set to `selective_color` and `version` set to `1`. Measure small representative patches in the working stage on the revision immediately before the edit. Read the three means under `measurement.channels` in RGB order and use them as `source` values. The `target` uses the same linear working RGB units.

To recolor blue fabric while holding a nearby blue logo, give the fabric anchor its desired target and set the logo anchor’s target to its measured source. The radius is a three-dimensional OKLab distance, so lightness and chroma can help separate similar hues. Both anchors use the pixel entering the operation and contribute to the same result. Try a smaller radius to contain the edit, then compare the fabric, logo, and transition at native resolution. Add a spatial mask when different areas have indistinguishable working colors.

## Local color casts

Use `neutral-patch` or `quanta_neutral_patch` with a retained correction `mask` and a small `region` or a `point` on an expected neutral surface. Pass the preview's `frame` to use its coordinates. Without a frame ID, coordinates are on the native canvas. Choose a visible patch away from clipping inside the mask's full-coverage interior.

The picker calculates a diagonal `rgb_matrix` that scales each positive mean channel toward the patch's original Rec.709 luminance. It samples linear working RGB weighted by alpha and mask coverage. It returns the proposed `edit` and the actual `before` and `after` means from the base and a temporary candidate. Partial coverage or later operations can leave a residual cast. Apply the edit to the reported base `revision` when the result is suitable. Discover `correct_local_color_cast` to run the mask, patch, and aligned comparison workflow.

## Clone sampling and grades

`clone` runs in the Detail stage, after Light operations such as `monochrome`, exposure and `hue_grade`, even when those edits were added later. A retained `sample_revision` supplies the named revision's developed working RGB before its geometry and output view. The clone blends those values into the candidate in linear light and preserves the destination alpha. An orange donor pinned before `monochrome` can therefore put color back into a grayscale image.

`apply` returns a `clone_sample_grade_mismatch` warning for an active pinned clone when the candidate and donor differ in the order, settings or masks of their Light operations. This comparison uses the recipe, so the warning can also appear when a mask limits the grade away from the repair. Set `sample_revision` to `"upstream"` to use the current recipe's pixels immediately before the clone, or pin a revision with the intended donor colors. Changing the sample can also change earlier retouch detail at the donor location. Check the repaired area and its surroundings in the candidate preview.

## Output view

`describe` exposes the resolved signal and grid at each step for full-resolution sRGB delivery. In renderer 2.0.0 the view follows working-light geometry and resizing. Output sharpening and mask overlays operate on linear display samples. The `srgb` profile applies the sRGB transfer at the end. `linear_srgb` delivers the same bounded display view with linear transfer. `working` preserves working values and bypasses the display view and output sharpening.

Luminance masks evaluate the named revision before its output view using that revision's pinned working signal. Retouch reads a named revision’s samples in the same linear working transfer before mixing.

RAW uses `raw-sdr-v1`. The transform computes luminance from linear sRGB with weights 0.2126, 0.7152 and 0.0722. Luminance at or below zero maps to black. The curve preserves positive luminance through 0.75. Above 0.75 it approaches 1 with a continuous shoulder given by `0.75 + 0.25 * (Y - 0.75) / (Y - 0.50)`, where `Y` is the input luminance. The view first scales RGB by the luminance ratio. If the resulting RGB falls outside the display gamut, it reduces chroma uniformly toward a neutral of the same luminance until all three channels fit. This preserves luminance and the linear RGB hue direction. Highlight detail that the working signal contains remains distinguishable above scene white.

Scene-linear raster sources, including explicit scene-linear TIFF, use `scene-clip-v1`. This view bounds RGB to the display interval. Display-referred raster sources use `srgb` to bound RGB after explicit edits while preserving the input display intent.

### Filmic RGB

Add one `filmic_rgb` version 1 node to a RAW or scene-linear recipe to select the `filmic-rgb-v1` SDR view. It runs after geometry and resizing, before output sharpening and the delivery transfer. An empty `params` object uses the defaults below. Removing the node restores the source's default view.

| Parameter | Default | Effect |
| --- | --- | --- |
| `black_ev` | −8 | Scene exposure that maps to display black, from −16 to −1 EV relative to 18% gray. Lower it to retain deeper shadows. |
| `white_ev` | +4 | Scene exposure that maps to display white, from +1 to +16 EV relative to 18% gray. Raise it to give brighter detail more headroom. |
| `contrast` | 1 | Multiplier on the slope at 18% gray, from 0.5 to 2. |
| `highlight_desaturation` | 0.25 | Additional chroma reduction from 0 to 1. The effect starts at 50% linear output luminance and increases smoothly toward white. |

The curve maps Rec.709 working luminance in stops around 18% gray. Its toe and shoulder meet at gray with the same slope, then flatten at their black and white endpoints. The transform scales RGB together, reduces highlight chroma, and fits remaining out-of-gamut colors toward a neutral of the same output luminance. This keeps the linear RGB hue direction for signed or saturated inputs. The render and export settings record the resolved parameters. `working` still returns the pre-view scene signal.

The scene endpoints and contrast controls follow the photographic workflow used by darktable and Ansel. Blender's AgX, darktable's AgX, and Ansel's Filmic v8 instead apply their tone scale within a dedicated rendering color space, which can trade hue shifts for more gradual bleaching of saturated light sources. Quanta uses its existing luminance-preserving sRGB gamut fit so that the highlight desaturation control can reduce chroma independently of the tone curve. [Blender color management](https://docs.blender.org/manual/en/4.5/render/color_management.html), [darktable Filmic RGB](https://docs.darktable.org/usermanual/5.6/en/module-reference/processing-modules/filmic-rgb/), [darktable AgX](https://docs.darktable.org/usermanual/5.6/en/module-reference/processing-modules/agx/), [Ansel Filmic](https://ansel.photos/en/doc/views/darkroom/modules/filmic/)

### Display P3 and coated offset proof

Set `profile` to `display_p3` on `render`, `explain`, `measure`, or `export` to select D65 Display P3 with the sRGB transfer function. The view computes tone in the working space and converts to the destination primaries before fitting the gamut. The default `gamut_mapping: "luminance_preserving"` pulls out-of-gamut colors toward neutral at equal luminance. An explicit `clip` independently clamps the three destination channels. The mapping runs before output sharpening. To compare the same policy across deliverables, set `gamut_mapping` to the same value on both the P3 and sRGB requests. Judge in-gamut colors in color-managed previews, since their numeric RGB values depend on the primaries.

For a coated offset review, use `render` with `proof: "fogra39_coated"` and the sRGB output profile. The proof converts the developed P3 view through the pinned FOGRA39L CMYK ICC profile and back to sRGB using relative colorimetric intent. It simulates the print gamut and ink contrast with the paper white adapted to the display white. Use the same candidate and crop for a clean preview and the proof when checking differences in dense reds or shadow detail. `explain` shows the resolved gamut mapping, profile digests, and proof transform. Export rejects the `proof` field. [Profile provenance](../crates/quanta-io/profiles/README.md)

## Black measurements

For `measure` with `stage` set to `output` and `profile` set to `srgb`, set `measurement.black_threshold_srgb8` to a code from 0 to 255. The result at `measurement.black` reports `exact_weight`, `exact_fraction`, `near_weight`, and `near_fraction` alongside the requested `threshold_srgb8`. Exact black requires all three delivered RGB codes to equal zero. Near black includes every pixel whose three codes are each at or below the threshold, including exact black. The codes use the same clamping and rounding as an 8-bit straight-alpha sRGB export.

Weights follow the existing output measurement and use alpha multiplied by optional mask coverage. Fractions divide the matching weight by the total measurement weight and are `null` when that weight is zero. Measure the selected interior and protected neighboring area with separate `measurement.region` rectangles on the same observed frame at the same resolution. The black statistics require a built-in renderer.

## Transparent cutouts

`mask_to_alpha` v1 multiplies the source's existing alpha by the retained mask's coverage on the source grid. The mask's fractional values form the matte through geometry and resizing. Set `decontaminate` from 0 to 1 to correct mixed-edge RGB in working linear light. The default of 0 uses the mask alone. At positive strength the renderer looks for the nearest opaque source sample outside the mask, within `radius` full-resolution pixels, and estimates the edge color before the original backdrop mixed into it. At very low coverage the correction uses a nearby fully covered color when available to limit noise. Edge RGB stays unchanged where the search finds no reliable background sample.

Use `mask` with `refine` geometry and a positive `edge_radius` to trace fractional edges from a coarse selection. Discover `extract_subject` to review the retained mask and cutout at native scale. For `render`, supply `background` as three sRGB byte values to preview the cutout on white, black, or a custom solid backdrop. Quanta composites the preview in linear light. Export straight alpha with PNG or TIFF. Use 16-bit output to retain finer alpha steps when needed.

## Export settings

`profile` selects `srgb`, `display_p3`, or `linear_srgb`. JPEG exports `srgb` and `display_p3` at 8 bits. PNG and TIFF export those two profiles at 8 or 16 bits. Display P3 always embeds the pinned ICC profile and reopens in signed linear working RGB so colors outside sRGB remain available for editing. TIFF also exports `linear_srgb` at 16 bits. Linear-sRGB TIFF from renderer 2.0.0 contains bounded display output. It carries the Quanta display-linear sRGB ICC by default and reopens as display-referred RGB with linear transfer. For a stripped 2.0.0 linear TIFF, pass `display-linear-srgb-v1` to `open`. Resize, exact regions and output sharpening use the same render settings as a preview. The receipt identifies the revision, view, output grid, bit depth, alpha handling, encoder, compression, metadata policy and profile digest.

| Format | Alpha handling | Compression |
| --- | --- | --- |
| JPEG | `auto` or `composite_white` | Baseline 4:4:4, controlled by `jpeg_quality` from 1 to 100 |
| PNG | `auto`, `straight` or `composite_white` | `none`, `fast`, `balanced` or `high`. `auto` selects `balanced`. |
| TIFF | `auto`, `straight` or `composite_white` | `none` or `deflate`. `auto` selects `none`. |

For PNG and TIFF, `auto` preserves straight alpha. `composite_white` combines the sample with white in linear light and saves RGB. `metadata` defaults to `color_only`, which writes the output color tag or profile. `strip` omits that color metadata. Core format tags necessary to decode the output remain. Orientation is already applied to the delivered samples, and TIFF carries orientation 1. To reopen stripped TIFF, use the matching explicit source interpretation.

A sibling temporary file is validated and published atomically. The original cannot be used as an export destination, including through a hard link or symbolic link. An existing export requires `replace: true` to replace. The release check independently reopens the encoded JPEG, PNG and TIFF to confirm delivered metadata and quantization. [Recovery](RECOVERY.md)
