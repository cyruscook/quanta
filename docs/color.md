# Color and delivery

The source fingerprint, decoded interpretation, renderer version, profile and calibration dependencies travel with the recipe. `open` reports the source dimensions before orientation, the selected plane, sample bit depth, transfer, alpha and interpretation basis. `describe` reports the same source interpretation and the verified codec matrix. Image coordinates after orientation use the top-left origin documented by each render frame.

## Source interpretation

Quanta works in sRGB primaries with either a scene-linear or display-referred domain. Native RAW and explicit scene-linear RGB16 TIFF use scene-linear values. JPEG and ordinary PNG use display-referred values. A PNG gamma of 1 describes its sample transfer. To identify an untagged PNG as scene-linear, pass `scene-linear-srgb-v1` to `open`. For scene-linear RAW or TIFF development, an exposure of +1 EV doubles an unclipped sample.

Embedded RGB or grayscale ICC in JPEG or PNG takes precedence over a raster fallback. The transform uses relative colorimetric intent and floating-point samples. A supported PNG sRGB chunk supplies sRGB directly. When only gAMA is present, Quanta uses the declared transfer with sRGB primaries and reports that assumption. Untagged JPEG and PNG default to `untagged-srgb-fallback-v1`. Explicit interpretation selectors must agree with embedded transfer and profile constraints. Malformed embedded profiles return an error.

Untagged TIFF requires `srgb-v1` or, for unsigned 16-bit data, `scene-linear-srgb-v1`. A verified embedded Quanta linear sRGB ICC identifies scene-linear RGB16. Other supported RGB ICC profiles enter display-referred development through a relative-colorimetric transform. The TIFF paths accept single-plane chunky RGB or unassociated RGBA in uncompressed or Deflate strips. Deflate can use the horizontal predictor. Multi-plane photographs, associated alpha and unverified layout or compression combinations return structured errors.

RAW probing selects the supported recording mode from container and decoder metadata. The Canon 7D uses a pinned D65 matrix and the camera's embedded capture calibration. The Raspberry Pi HQ Bayer and Adobe-converted Canon 5D Mark III linear RGB DNGs use their D65 forward matrix, with Bradford adaptation from XYZ D50 to D65. Their active-area selection, sample values, black and white levels and as-shot gains are verified against the camera corpus. Bayer data uses the reference demosaic. Linear DNG carries an interleaved sensor RGB plane. A tagged reduced preview is outside the selected DNG photographic plane. [Camera corpus](../tests/fixtures/raw/manifest.json)

## Export settings

`profile` selects `srgb` or `linear_srgb`. JPEG and PNG export `srgb`. TIFF exports `srgb` at 8 or 16 bits and `linear_srgb` at 16 bits. Resize, exact regions and output sharpening use the same render settings as a preview. The receipt identifies the revision, renderer settings, output grid, bit depth, alpha handling, encoder, compression, metadata policy and profile digest.

| Format | Alpha handling | Compression |
| --- | --- | --- |
| JPEG | `auto` or `composite_white` | Baseline 4:4:4, controlled by `jpeg_quality` from 1 to 100 |
| PNG | `auto`, `straight` or `composite_white` | `none`, `fast`, `balanced` or `high`. `auto` selects `balanced`. |
| TIFF | `auto`, `straight` or `composite_white` | `none` or `deflate`. `auto` selects `none`. |

For PNG and TIFF, `auto` preserves straight alpha. `composite_white` combines the sample with white in linear light and saves RGB. `metadata` defaults to `color_only`, which writes the output color tag or profile. `strip` omits that color metadata. Core format tags necessary to decode the output remain. Orientation is already applied to the delivered samples, and TIFF carries orientation 1. To reopen stripped TIFF, use the matching explicit source interpretation.

A sibling temporary file is validated and published atomically. The original cannot be used as an export destination, including through a hard link or symbolic link. An existing export requires `replace: true` to replace. The release check independently reopens the encoded JPEG, PNG and TIFF to confirm delivered metadata and quantization. [Recovery](RECOVERY.md)
