# Color and delivery

The source fingerprint, decoded interpretation, renderer version, profile and calibration dependencies travel with the recipe. `open` reports the source dimensions before orientation, the selected plane, sample bit depth, transfer, alpha and interpretation basis. `describe` reports the same source interpretation and the verified codec matrix. Image coordinates after orientation use the top-left origin documented by each render frame.

## Source interpretation

Quanta works in D65 sRGB primaries after source interpretation. Renderer 2.0.0 uses linear-light samples for exposure, masked blending, filtering and geometry resampling. An exposure of +1 EV doubles the working RGB values before the output view.

Native RAW and explicit scene-linear RGB16 TIFF use scene-linear values. JPEG and ordinary PNG retain display intent when their transfer is decoded to linear light. With no edits or resizing, encoding that display signal to sRGB retains its original appearance at the same sample precision. JPEG delivery remains lossy. A PNG gamma of 1 describes its sample transfer. To identify an untagged PNG as scene-linear, pass `scene-linear-srgb-v1` to `open`.

Embedded RGB or grayscale ICC in JPEG or PNG takes precedence over a raster fallback. The transform uses relative colorimetric intent and floating-point samples. A supported PNG sRGB chunk supplies sRGB directly. When only gAMA is present, Quanta uses the declared transfer with sRGB primaries and reports that assumption. Untagged JPEG and PNG default to `untagged-srgb-fallback-v1`. Explicit interpretation selectors must agree with embedded transfer and profile constraints. Malformed embedded profiles return an error.

Untagged TIFF requires `srgb-v1` or, for unsigned 16-bit data, `scene-linear-srgb-v1`. A verified embedded Quanta linear sRGB ICC identifies scene-linear RGB16. Other supported RGB ICC profiles enter display-referred development through a relative-colorimetric transform. The TIFF paths accept single-plane chunky RGB or unassociated RGBA in uncompressed or Deflate strips. Deflate can use the horizontal predictor. Multi-plane photographs, associated alpha and unverified layout or compression combinations return structured errors.

RAW probing selects the supported recording mode from container and decoder metadata. The Canon 7D uses a pinned D65 matrix and the camera's embedded capture calibration. The Raspberry Pi HQ Bayer and Adobe-converted Canon 5D Mark III linear RGB DNGs use their D65 forward matrix, with Bradford adaptation from XYZ D50 to D65. Their active-area selection, sample values, black and white levels and as-shot gains are verified against the camera corpus. Bayer data uses the reference demosaic. Linear DNG carries an interleaved sensor RGB plane. A tagged reduced preview is outside the selected DNG photographic plane. [Camera corpus](../tests/fixtures/raw/manifest.json)

## Output view

`describe` exposes the resolved signal and grid at each step for full-resolution sRGB delivery. In renderer 2.0.0 the view follows working-light geometry and resizing. Output sharpening and mask overlays operate on linear display samples. The `srgb` profile applies the sRGB transfer at the end. `linear_srgb` delivers the same bounded display view with linear transfer. `working` preserves working values and bypasses the display view and output sharpening.

Luminance masks evaluate the named revision before its output view using that revision's pinned working signal. Retouch converts a named revision's samples to the target working transfer before mixing.

RAW uses `raw-sdr-v1`. The transform computes luminance from linear sRGB with weights 0.2126, 0.7152 and 0.0722. Luminance at or below zero maps to black. The curve preserves positive luminance through 0.75. Above 0.75 it approaches 1 with a continuous shoulder given by `0.75 + 0.25 * (Y - 0.75) / (Y - 0.50)`, where `Y` is the input luminance. The view first scales RGB by the luminance ratio. If the resulting RGB falls outside the display gamut, it reduces chroma uniformly toward a neutral of the same luminance until all three channels fit. This preserves luminance and the linear RGB hue direction. Highlight detail that the working signal contains remains distinguishable above scene white.

Scene-linear raster sources, including explicit scene-linear TIFF, use `scene-clip-v1`. This view bounds RGB to the display interval. Display-referred raster sources use `srgb` to bound RGB after explicit edits while preserving the input display intent. Historical recipes use their pinned renderer and view behavior.

## Export settings

`profile` selects `srgb` or `linear_srgb`. JPEG and PNG export `srgb`. TIFF exports `srgb` at 8 or 16 bits and `linear_srgb` at 16 bits. Linear-sRGB TIFF contains bounded display output with linear RGB samples and the Quanta linear sRGB ICC profile by default. Resize, exact regions and output sharpening use the same render settings as a preview. The receipt identifies the revision, view, output grid, bit depth, alpha handling, encoder, compression, metadata policy and profile digest.

| Format | Alpha handling | Compression |
| --- | --- | --- |
| JPEG | `auto` or `composite_white` | Baseline 4:4:4, controlled by `jpeg_quality` from 1 to 100 |
| PNG | `auto`, `straight` or `composite_white` | `none`, `fast`, `balanced` or `high`. `auto` selects `balanced`. |
| TIFF | `auto`, `straight` or `composite_white` | `none` or `deflate`. `auto` selects `none`. |

For PNG and TIFF, `auto` preserves straight alpha. `composite_white` combines the sample with white in linear light and saves RGB. `metadata` defaults to `color_only`, which writes the output color tag or profile. `strip` omits that color metadata. Core format tags necessary to decode the output remain. Orientation is already applied to the delivered samples, and TIFF carries orientation 1. To reopen stripped TIFF, use the matching explicit source interpretation.

A sibling temporary file is validated and published atomically. The original cannot be used as an export destination, including through a hard link or symbolic link. An existing export requires `replace: true` to replace. The release check independently reopens the encoded JPEG, PNG and TIFF to confirm delivered metadata and quantization. [Recovery](RECOVERY.md)
