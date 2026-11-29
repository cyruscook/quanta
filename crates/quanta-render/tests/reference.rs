use std::collections::BTreeMap;

use quanta_core::{
    Alpha, Baseline, CanvasGeometry, Edit, InputDomain, Interpretation, LEGACY_RENDERER_VERSION,
    MaskKind, MaskOperation, Node, Recipe, Rect, SourceIdentity, Transfer,
};
use quanta_io::{
    DecodedImage, DecodedPixels, ExportFormat, ExportOptions, ImageInfo, RawLayout, RawPlane,
    decode, encode,
};
use quanta_render::{
    MaskResources, MeasureSpec, MeasureStage, OutputProfile, RenderSpec, compare, create_mask,
    measure, pack_pixels, point_to_source, render, write_packed_pixels,
};
use serde_json::{Value, json};

fn raster(width: u32, height: u32, orientation: u8, pixels: Vec<[f32; 4]>) -> DecodedImage {
    DecodedImage {
        info: ImageInfo {
            plane: 0,
            format: "reference-raster".into(),
            interpretation: Interpretation {
                domain: InputDomain::SceneLinear,
                width,
                height,
                orientation,
                bit_depth: 32,
                profile: "linear-srgb".into(),
                transfer: Transfer::Linear,
                alpha: Alpha::Straight,
                decoder: "test-reference".into(),
            },
            interpretation_basis: "declared".into(),
            icc_digest: None,
            raw: None,
        },
        pixels: DecodedPixels::Raster(pixels),
    }
}

fn baseline(image: &DecodedImage) -> Recipe {
    Recipe::new(SourceIdentity {
        digest: "0".repeat(64),
        plane: image.info.plane,
        interpretation: image.info.interpretation.clone(),
    })
}

fn insert(id: &str, kind: &str, params: Value, mask: Option<String>) -> Edit {
    Edit::Insert {
        node: Node {
            id: id.into(),
            kind: kind.into(),
            version: 1,
            params: serde_json::from_value(params).unwrap(),
            mask,
        },
        after: None,
    }
}

fn working() -> RenderSpec {
    RenderSpec {
        profile: OutputProfile::Working,
        ..RenderSpec::default()
    }
}

#[test]
fn jpeg_round_trip_keeps_appearance_and_exposure_and_resize_mix_light() {
    let chart: Vec<_> = (0..8)
        .flat_map(|_| {
            [
                [0.0, 0.0, 0.0, 1.0],
                [0.5, 0.5, 0.5, 1.0],
                [1.0; 4],
                [0.9, 0.15, 0.6, 1.0],
            ]
            .into_iter()
            .flat_map(|pixel| [pixel; 8])
        })
        .collect();
    let options = ExportOptions {
        format: ExportFormat::Jpeg,
        quality: 100,
        ..ExportOptions::default()
    };
    let jpeg = encode(32, 8, &chart, &options).unwrap();
    let image = decode(&jpeg, None, None).unwrap();
    let recipe = baseline(&image);
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let base = render(&image, &recipe, "base", &RenderSpec::default(), resources).unwrap();
    let DecodedPixels::Raster(source) = &image.pixels else {
        panic!("JPEG must decode to a raster");
    };
    for (pixel, source_pixel) in base.pixels.iter().zip(source) {
        for (sample, expected) in pixel.iter().zip(source_pixel) {
            assert!((sample - expected).abs() < 1e-6);
        }
    }
    let jpeg = encode(32, 8, &base.pixels, &options).unwrap();
    let DecodedPixels::Raster(round_trip) = decode(&jpeg, None, None).unwrap().pixels else {
        panic!("JPEG must decode to a raster");
    };
    for (pixel, source_pixel) in round_trip.iter().zip(source) {
        for (sample, expected) in pixel.iter().zip(source_pixel) {
            assert!((sample - expected).abs() < 2.1 / 255.0);
        }
    }

    let exposed = recipe
        .patch(&[insert("lift", "exposure", json!({"ev": 1}), None)])
        .unwrap();
    let exposed = render(&image, &exposed, "lift", &RenderSpec::default(), resources).unwrap();
    let middle = f64::from(source[12][0]);
    let middle_linear = ((middle + 0.055) / 1.055).powf(2.4);
    let expected = 1.055 * (middle_linear * 2.0).powf(1.0 / 2.4) - 0.055;
    assert!((f64::from(exposed.pixels[12][0]) - expected).abs() < 1e-6);
    let mixed = recipe
        .patch(&[insert(
            "seam",
            "crop",
            json!({ "x": 7, "y": 0, "width": 2, "height": 8 }),
            None,
        )])
        .unwrap();
    let mixed = render(
        &image,
        &mixed,
        "mixed",
        &RenderSpec {
            width: Some(1),
            height: Some(1),
            profile: OutputProfile::LinearSrgb,
            ..RenderSpec::default()
        },
        resources,
    )
    .unwrap();
    assert!((f64::from(mixed.pixels[0][0]) - middle_linear / 2.0).abs() < 1e-7);

    let mut legacy = recipe
        .patch(&[insert("lift", "exposure", json!({"ev": 1}), None)])
        .unwrap();
    legacy.renderer_version = LEGACY_RENDERER_VERSION.into();
    legacy.baseline =
        Baseline::for_renderer(InputDomain::DisplayReferred, LEGACY_RENDERER_VERSION).unwrap();
    let legacy = render(
        &image,
        &legacy,
        "lift-v1",
        &RenderSpec::default(),
        resources,
    )
    .unwrap();
    assert_eq!(legacy.pixels[12][0], (source[12][0] * 2.0).min(1.0));
}

#[test]
fn v2_luminance_and_retouch_can_read_pinned_v1_display_samples() {
    let mut image = raster(2, 1, 1, vec![[0.25, 0.25, 0.25, 1.0], [0.5, 0.5, 0.5, 1.0]]);
    image.info.interpretation.domain = InputDomain::DisplayReferred;
    image.info.interpretation.transfer = Transfer::Srgb;
    let recipe = baseline(&image);
    let mut legacy = recipe.clone();
    legacy.renderer_version = LEGACY_RENDERER_VERSION.into();
    legacy.baseline =
        Baseline::for_renderer(InputDomain::DisplayReferred, LEGACY_RENDERER_VERSION).unwrap();
    let recipes = BTreeMap::from([("legacy".into(), legacy)]);
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let base = render(&image, &recipe, "base", &working(), resources).unwrap();
    let mask = create_mask(
        &base.frame,
        MaskKind::LuminanceRange {
            min: 0.21,
            max: 0.22,
            feather: 0.0,
            upstream_revision: "legacy".into(),
        },
    )
    .unwrap();
    let masks = BTreeMap::from([(mask.id.clone(), mask.clone())]);
    let resources = MaskResources {
        masks: &masks,
        ..resources
    };
    let coverage = render(
        &image,
        &recipe,
        "coverage",
        &RenderSpec {
            coverage: Some(mask.id),
            ..RenderSpec::default()
        },
        resources,
    )
    .unwrap();
    assert_eq!(coverage.pixels, [[0.0, 0.0, 0.0, 1.0], [1.0; 4]]);

    let cloned = recipe
        .patch(&[insert(
            "clone",
            "clone",
            json!({
                "frame": "source", "source": [1.5, 0.5], "target": [0.5, 0.5],
                "radius": 0.5, "sample_revision": "legacy"
            }),
            None,
        )])
        .unwrap();
    let cloned = render(&image, &cloned, "cloned", &working(), resources).unwrap();
    assert_eq!(cloned.pixels, vec![base.pixels[1]; 2]);
}

#[test]
fn raw_display_view_rolls_off_textured_highlights_and_fits_saturated_patches() {
    let camera = [
        [0, 0, 0],
        [125, 125, 125],
        [187, 187, 187],
        [188, 188, 188],
        [250, 250, 250],
        [375, 375, 375],
        [400, 400, 400],
        [450, 450, 450],
        [750, 100, 50],
    ];
    let width = camera.len() as u32;
    let mut image = raster(width, 1, 1, vec![]);
    image.info.interpretation.domain = InputDomain::Raw;
    image.info.interpretation.alpha = Alpha::None;
    image.pixels = DecodedPixels::Raw(RawPlane {
        samples: camera.into_iter().flatten().collect(),
        width,
        height: 1,
        active_area: [0, 0, width, 1],
        layout: RawLayout::LinearRgb,
        black_levels: [0.0; 3],
        white_levels: [1000.0; 3],
        bayer_black_levels: None,
        bayer_white_levels: None,
        as_shot_wb: [4.0; 3],
        camera_to_xyz: [
            [0.412_456_4, 0.357_576_1, 0.180_437_5],
            [0.212_672_9, 0.715_152_2, 0.072_175],
            [0.019_333_9, 0.119_192, 0.950_304_1],
        ],
    });
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let recipe = baseline(&image);
    let developed = render(&image, &recipe, "working", &working(), resources).unwrap();
    let spec = RenderSpec {
        profile: OutputProfile::LinearSrgb,
        ..RenderSpec::default()
    };
    let linear = render(&image, &recipe, "linear", &spec, resources).unwrap();
    let srgb = render(&image, &recipe, "srgb", &RenderSpec::default(), resources).unwrap();
    assert_eq!(linear.settings.view, "raw-sdr-v1");
    assert_eq!(srgb.settings.view, linear.settings.view);
    assert_eq!(developed.settings.view, "working-identity");
    assert!(developed.pixels[7][0] > 1.5);

    assert_eq!(linear.pixels[0], [0.0, 0.0, 0.0, 1.0]);
    assert!((linear.pixels[1][0] - 0.5).abs() < 1e-6);
    assert!((linear.pixels[4][0] - 0.875).abs() < 1e-6);
    for ramp in [linear.pixels.as_slice(), srgb.pixels.as_slice()] {
        for pair in ramp[..8].windows(2) {
            assert!(pair[0][0] < pair[1][0] && pair[1][0] < 1.0);
        }
        for pixel in &ramp[..8] {
            assert!((pixel[0] - pixel[2]).abs() < 1e-6);
        }
    }
    let highlight_codes: Vec<_> = srgb.pixels[5..8]
        .iter()
        .map(|pixel| (255.0 * pixel[0]).round() as u8)
        .collect();
    assert_eq!(highlight_codes, [248, 249, 250]);

    let [r, g, b, a] = linear.pixels[8];
    assert_eq!([r, a], [1.0, 1.0]);
    assert!(r > g && g > b && b > 0.0);
    let [wr, wg, wb, _] = developed.pixels[8];
    let hue_direction = |r: f32, g: f32, b: f32| (g - b) / (r - b);
    assert!((hue_direction(r, g, b) - hue_direction(wr, wg, wb)).abs() < 1e-6);

    let sharpened = recipe
        .patch(&[insert(
            "sharpen",
            "sharpen",
            json!({"amount": 0.5, "radius": 1}),
            None,
        )])
        .unwrap();
    let working_sharpened = render(&image, &sharpened, "working", &working(), resources).unwrap();
    assert!(working_sharpened.settings.sharpening.is_empty());
    assert_eq!(working_sharpened.pixels, developed.pixels);
    let linear_sharpened = render(&image, &sharpened, "linear", &spec, resources).unwrap();
    assert_ne!(linear_sharpened.pixels, linear.pixels);

    let mut legacy = recipe;
    legacy.renderer_version = LEGACY_RENDERER_VERSION.into();
    legacy.baseline = Baseline::for_renderer(InputDomain::Raw, LEGACY_RENDERER_VERSION).unwrap();
    let legacy = render(&image, &legacy, "legacy", &spec, resources).unwrap();
    assert_eq!(legacy.pixels[5..8], [[1.0; 4]; 3]);
}

#[test]
fn gradient_endpoints_include_frame_edges() {
    let image = raster(600, 800, 1, vec![[0.125, 0.25, 0.375, 1.0]; 600 * 800]);
    let rendered = render(
        &image,
        &baseline(&image),
        "base",
        &working(),
        MaskResources {
            masks: &BTreeMap::new(),
            rasters: &BTreeMap::new(),
            recipes: &BTreeMap::new(),
        },
    )
    .unwrap();
    let frame = rendered.frame;
    let mut explicit = frame.clone();
    explicit.source_to_frame = None;
    explicit.geometry = Some(CanvasGeometry::oriented(600, 800, 1).unwrap().map);

    for frame in [&frame, &explicit] {
        for (start, end) in [
            ([300.0, 800.0], [300.0, 0.0]),
            ([0.0, 400.0], [600.0, 400.0]),
        ] {
            let kind = MaskKind::Gradient { start, end };
            assert_eq!(create_mask(frame, kind.clone()).unwrap().kind, kind);
        }
        for (start, end, field) in [
            ([300.0, 800.01], [300.0, 0.0], "start"),
            ([300.0, 800.0], [-0.01, 0.0], "end"),
            ([300.0, 800.0], [300.0, 800.0], "end"),
        ] {
            let error = create_mask(frame, MaskKind::Gradient { start, end }).unwrap_err();
            assert_eq!(error.code, "invalid_parameter");
            assert_eq!(error.field.as_deref(), Some(field));
        }
        assert!(point_to_source(frame, [300.0, 800.0]).is_err());
    }
}

#[test]
fn masked_scene_linear_exposure_uses_coverage_before_the_view() {
    let image = raster(3, 1, 1, vec![[0.125, 0.25, 0.375, 1.0]; 3]);
    let base = baseline(&image);
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let before = render(&image, &base, "base", &working(), resources).unwrap();
    let gradient = create_mask(
        &before.frame,
        MaskKind::Gradient {
            start: [0.5, 0.5],
            end: [2.5, 0.5],
        },
    )
    .unwrap();
    let recipe = base
        .patch(&[insert(
            "lift",
            "exposure",
            json!({ "ev": 1 }),
            Some(gradient.id.clone()),
        )])
        .unwrap();
    let masks = BTreeMap::from([(gradient.id.clone(), gradient)]);
    let after = render(
        &image,
        &recipe,
        "lift",
        &working(),
        MaskResources {
            masks: &masks,
            ..resources
        },
    )
    .unwrap();
    for (index, factor) in [1.0, 1.5, 2.0].into_iter().enumerate() {
        for channel in 0..3 {
            assert_eq!(
                after.pixels[index][channel],
                before.pixels[index][channel] * factor
            );
        }
        assert_eq!(after.pixels[index][3], 1.0);
    }
    let packed = pack_pixels(&after.pixels);
    let mut streamed = Vec::new();
    write_packed_pixels(&after.pixels, &mut streamed).unwrap();
    assert_eq!(packed, streamed);
    assert_eq!(quanta_core::sha256(&packed), after.pixel_digest);
}

#[test]
fn rgb_matrix_applies_row_major_coefficients_and_blends_by_mask() {
    let input = [0.125, 0.375, 0.75, 0.5];
    let image = raster(3, 1, 1, vec![input; 3]);
    let base = baseline(&image);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let before = render(&image, &base, "base", &working(), resources).unwrap();
    let gradient = create_mask(
        &before.frame,
        MaskKind::Gradient {
            start: [0.5, 0.5],
            end: [2.5, 0.5],
        },
    )
    .unwrap();
    let graded = base
        .patch(&[insert(
            "grade",
            "rgb_matrix",
            json!({"matrix": [[0, 0, 2], [1, 0, 0], [0, -1, 0]]}),
            Some(gradient.id.clone()),
        )])
        .unwrap();
    let masks = BTreeMap::from([(gradient.id.clone(), gradient)]);
    let result = render(
        &image,
        &graded,
        "graded",
        &working(),
        MaskResources {
            masks: &masks,
            ..resources
        },
    )
    .unwrap();
    assert_eq!(
        result.pixels,
        [
            input,
            [0.8125, 0.25, 0.1875, 0.5],
            [1.5, 0.125, -0.375, 0.5]
        ]
    );

    let invalid = base
        .patch(&[insert(
            "overflow",
            "rgb_matrix",
            json!({"gains": [1, 1, f64::MAX]}),
            None,
        )])
        .unwrap();
    let error = render(&image, &invalid, "overflow", &working(), resources).unwrap_err();
    assert_eq!(error.code, "render_error");
    assert_eq!(error.node_id.as_deref(), Some("overflow"));
}

#[test]
fn hue_grade_feathers_across_the_angle_seam_and_protects_other_colors() {
    let at_359 = [0.5852836, 0.1560509, 0.268145, 0.5];
    let chips = [
        at_359,
        at_359,
        at_359,
        [0.590209, 0.1557902, 0.2570439, 0.25], // 1°
        [0.6076926, 0.1559984, 0.2098321, 1.0], // 10°
        [0.5954962, 0.1798612, 0.0762133, 1.0], // 45°, outside the range
        [0.274625; 4],                          // Neutral
        [0.2820804, 0.2717793, 0.2741768, 1.0], // 1° with chroma below the neutral threshold
        [4.682268, 1.248407, 2.14516, 1.0],     // 359° at twice the OKLab lightness
        [1.520539, -0.0908985, 0.2855312, 1.0], // 1° with signed working RGB
    ];
    let image = raster(chips.len() as u32, 1, 1, chips.to_vec());
    let base = baseline(&image);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let before = render(&image, &base, "base", &working(), resources).unwrap();
    let gradient = create_mask(
        &before.frame,
        MaskKind::Gradient {
            start: [0.5, 0.5],
            end: [2.5, 0.5],
        },
    )
    .unwrap();
    let grade = base
        .patch(&[insert(
            "seam",
            "hue_grade",
            json!({"center_degrees": 0, "width_degrees": 40, "shift_degrees": 35, "chroma_factor": 0.4}),
            Some(gradient.id.clone()),
        )])
        .unwrap();
    let masks = BTreeMap::from([(gradient.id.clone(), gradient)]);
    let result = render(
        &image,
        &grade,
        "graded",
        &working(),
        MaskResources {
            masks: &masks,
            ..resources
        },
    )
    .unwrap();

    for index in [0, 5, 6, 7] {
        assert_eq!(result.pixels[index], before.pixels[index]);
    }
    let graded_359 = [0.4051441, 0.2345171, 0.2014937];
    for (index, expected) in [
        (
            1,
            std::array::from_fn(|i| (graded_359[i] + at_359[i]) * 0.5),
        ),
        (2, graded_359),
        (3, [0.4041927, 0.2353538, 0.1982203]),
        (4, [0.5095763, 0.198873, 0.1710502]),
        (8, [3.241153, 1.876137, 1.61195]),
        (9, [0.8063395, 0.1984776, 0.112831]),
    ] {
        for (actual, expected) in result.pixels[index][..3].iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 0.00001,
                "patch {index}: {actual} vs {expected}"
            );
        }
        assert_eq!(result.pixels[index][3], before.pixels[index][3]);
    }
}

#[test]
fn luminance_curve_preserves_rgb_ratios_and_blends_the_mapped_luminance() {
    let chromatic = [0.25, 0.125, 0.375, 0.5];
    let source = [
        chromatic,
        chromatic,
        chromatic,
        [0.25, 0.25, 0.25, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        [0.0, -0.25, 0.125, 1.0],
        [1.0, -0.2126 / 0.7152, 0.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
    ];
    let image = raster(source.len() as u32, 1, 1, source.to_vec());
    let base = baseline(&image);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let before = render(&image, &base, "base", &working(), resources).unwrap();
    let gradient = create_mask(
        &before.frame,
        MaskKind::Gradient {
            start: [0.5, 0.5],
            end: [2.5, 0.5],
        },
    )
    .unwrap();
    let toned = base
        .patch(&[insert(
            "tone",
            "luminance_curve",
            json!({"points": [[0, 0.125], [0.5, 0.875], [1, 1]]}),
            Some(gradient.id.clone()),
        )])
        .unwrap();
    let masks = BTreeMap::from([(gradient.id.clone(), gradient)]);
    let after = render(
        &image,
        &toned,
        "toned",
        &working(),
        MaskResources {
            masks: &masks,
            ..resources
        },
    )
    .unwrap();

    let chromatic_y = 0.2126 * 0.25 + 0.7152 * 0.125 + 0.0722 * 0.375;
    let scale = (0.125 + 1.5 * chromatic_y) / chromatic_y;
    assert_eq!(after.pixels[0], chromatic);
    for (index, factor) in [(1, (1.0 + scale) * 0.5), (2, scale)] {
        let pixel = after.pixels[index];
        for (actual, source) in pixel[..3].iter().zip(chromatic[..3].iter()) {
            assert!((f64::from(*actual) - f64::from(*source) * factor).abs() < 0.000_001);
        }
        assert_eq!(pixel[3], chromatic[3]);
    }
    assert_eq!(after.pixels[3], [0.5, 0.5, 0.5, 1.0]);
    assert_eq!(after.pixels[4], [0.125, 0.125, 0.125, 1.0]);
    assert_eq!(after.pixels[5], [0.125, -0.125, 0.25, 1.0]);
    assert_eq!(after.pixels[6], [1.125, source[6][1] + 0.125, 0.125, 1.0]);
    assert_eq!(after.pixels[7], source[7]);
}

#[test]
fn exif_orientation_and_scaled_crop_map_masks_back_to_the_same_source() {
    let markers = [
        [0.5, 0.5],
        [2.5, 0.5],
        [2.5, 1.5],
        [0.5, 1.5],
        [0.5, 0.5],
        [1.5, 0.5],
        [1.5, 2.5],
        [0.5, 2.5],
    ];
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    for (orientation, marker) in (1..=8).zip(markers) {
        let masks = BTreeMap::new();
        let mut pixels = vec![[0.125, 0.0, 0.0, 1.0]; 6];
        pixels[0] = [0.375, 0.0, 0.0, 1.0];
        let image = raster(3, 2, orientation, pixels);
        let base = baseline(&image);
        let resources = MaskResources {
            masks: &masks,
            rasters: &rasters,
            recipes: &recipes,
        };
        let full = render(&image, &base, "base", &working(), resources).unwrap();
        assert_eq!(point_to_source(&full.frame, marker).unwrap(), [0.5, 0.5]);
        let index = marker[1] as usize * full.frame.width as usize + marker[0] as usize;
        assert_eq!(full.pixels[index][0], 0.375);
        let cropped_recipe = base
            .patch(&[insert(
                "one-pixel",
                "crop",
                json!({ "x": marker[0] as u32, "y": marker[1] as u32, "width": 1, "height": 1 }),
                None,
            )])
            .unwrap();
        let cropped = render(
            &image,
            &cropped_recipe,
            "crop",
            &RenderSpec {
                long_edge: Some(2),
                ..working()
            },
            resources,
        )
        .unwrap();
        assert!(cropped.pixels.iter().all(|pixel| pixel[0] == 0.375));
        let mask = create_mask(
            &cropped.frame,
            MaskKind::Rectangle {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                height: 2.0,
                feather: 0.0,
            },
        )
        .unwrap();
        let mask_id = mask.id.clone();
        let edited = base
            .patch(&[insert(
                "local",
                "exposure",
                json!({"ev": 1}),
                Some(mask_id.clone()),
            )])
            .unwrap();
        let masks = BTreeMap::from([(mask_id, mask)]);
        let output = render(
            &image,
            &edited,
            "edited",
            &working(),
            MaskResources {
                masks: &masks,
                ..resources
            },
        )
        .unwrap();
        for (position, pixel) in output.pixels.iter().enumerate() {
            assert_eq!(pixel[0], if position == index { 0.75 } else { 0.125 });
        }
    }
}

#[test]
fn exact_regions_equal_full_frame_crops_through_sharpening_for_many_grid_sizes() {
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    for height in 3..6 {
        for width in 4..8 {
            let samples = (0..width * height)
                .map(|index| {
                    let value = (index % 7) as f32 / 9.0;
                    [
                        value,
                        value / 2.0,
                        0.0,
                        if index % 5 == 0 { 0.0 } else { 1.0 },
                    ]
                })
                .collect();
            let image = raster(width, height, 1, samples);
            let recipe = baseline(&image)
                .patch(&[insert(
                    "sharpen",
                    "sharpen",
                    json!({"amount": 0.7, "radius": 2}),
                    None,
                )])
                .unwrap();
            let spec = RenderSpec {
                long_edge: Some(width + 2),
                ..RenderSpec::default()
            };
            let full = render(&image, &recipe, "sharpened", &spec, resources).unwrap();
            let region = Rect {
                x: 1,
                y: 1,
                width: full.frame.width - 2,
                height: full.frame.height - 2,
            };
            let exact = render(
                &image,
                &recipe,
                "sharpened",
                &RenderSpec {
                    region: Some(region),
                    ..spec
                },
                resources,
            )
            .unwrap();
            let expected: Vec<_> = full
                .pixels
                .chunks_exact(full.frame.width as usize)
                .skip(1)
                .take(region.height as usize)
                .flat_map(|row| row[1..1 + region.width as usize].iter().copied())
                .collect();
            assert_eq!(pack_pixels(&exact.pixels), pack_pixels(&expected));
            assert_ne!(full.frame.id, exact.frame.id);
        }
    }
}

#[test]
fn visible_output_measurement_uses_alpha_and_soft_coverage() {
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let image = raster(
        3,
        1,
        1,
        vec![
            [1.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.5],
            [0.25, 0.25, 0.25, 1.0],
        ],
    );
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let rendered = render(
        &image,
        &baseline(&image),
        "base",
        &RenderSpec {
            profile: OutputProfile::LinearSrgb,
            ..RenderSpec::default()
        },
        resources,
    )
    .unwrap();
    let gradient = create_mask(
        &rendered.frame,
        MaskKind::Gradient {
            start: [0.5, 0.5],
            end: [2.5, 0.5],
        },
    )
    .unwrap();
    let empty = create_mask(
        &rendered.frame,
        MaskKind::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            feather: 0.0,
        },
    )
    .unwrap();
    let masks = BTreeMap::from([
        (gradient.id.clone(), gradient.clone()),
        (empty.id.clone(), empty.clone()),
    ]);
    let resources = MaskResources {
        masks: &masks,
        ..resources
    };
    let actual = measure(
        &image,
        &rendered,
        &MeasureSpec {
            mask: Some(gradient.id),
            ..MeasureSpec::default()
        },
        resources,
    )
    .unwrap();
    assert_eq!(actual.sample_count, 3);
    assert_eq!(actual.weight, 1.25);
    assert_eq!(actual.channels[0].clipped_weight, 0.25);
    assert_eq!(actual.channels[0].clipped_fraction, Some(0.2));
    assert!(
        serde_json::to_value(&actual)
            .unwrap()
            .get("black")
            .is_none()
    );
    let empty = measure(
        &image,
        &rendered,
        &MeasureSpec {
            mask: Some(empty.id),
            ..MeasureSpec::default()
        },
        resources,
    )
    .unwrap();
    assert_eq!(empty.weight, 0.0);
    assert_eq!(empty.channels[0].clipped_fraction, None);
}

#[test]
fn black_measurement_uses_delivered_joint_srgb8_codes_and_selection_weights() {
    let codes = [
        [0.0, 0.0, 0.0, 0.0],
        [0.49, 0.49, 0.49, 0.5],
        [3.49, 0.51, 0.0, 1.0],
        [3.51, 0.49, 0.0, 1.0],
        [0.49, 3.51, 0.0, 1.0],
        [0.49, 0.0, 3.51, 1.0],
    ];
    let image = raster(
        6,
        1,
        1,
        codes
            .into_iter()
            .map(|[r, g, b, a]| {
                let [r, g, b] = [r, g, b].map(|c| c / (255.0 * 12.92));
                [r, g, b, a]
            })
            .collect(),
    );
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let recipe = baseline(&image);
    let rendered = render(&image, &recipe, "base", &RenderSpec::default(), resources).unwrap();
    assert!(rendered.pixels[1][0] > 0.0);
    let png = encode(6, 1, &rendered.pixels, &ExportOptions::default()).unwrap();
    let DecodedPixels::Raster(delivered) = decode(&png, None, None).unwrap().pixels else {
        panic!("PNG must decode to a raster");
    };
    let delivered_codes: Vec<_> = delivered
        .iter()
        .map(|p| [p[0], p[1], p[2]].map(|c| (c * 255.0).round() as u8))
        .collect();
    assert_eq!(
        delivered_codes,
        [
            [0, 0, 0],
            [0, 0, 0],
            [3, 1, 0],
            [4, 0, 0],
            [0, 4, 0],
            [0, 0, 4]
        ]
    );

    let gradient = create_mask(
        &rendered.frame,
        MaskKind::Gradient {
            start: [0.5, 0.5],
            end: [4.5, 0.5],
        },
    )
    .unwrap();
    let id = gradient.id.clone();
    let masks = BTreeMap::from([(id.clone(), gradient)]);
    let resources = MaskResources {
        masks: &masks,
        ..resources
    };
    let region = |x| Rect {
        x,
        y: 0,
        width: 3,
        height: 1,
    };
    let spec = MeasureSpec {
        black_threshold_srgb8: Some(3),
        mask: Some(id),
        region: Some(region(0)),
        ..MeasureSpec::default()
    };
    let interior = measure(&image, &rendered, &spec, resources).unwrap();
    assert_eq!(interior.sample_count, 3);
    assert_eq!(interior.weight, 0.625);
    let black = interior.black.unwrap();
    assert_eq!(black.threshold_srgb8, 3);
    assert_eq!(black.exact_weight, 0.125);
    assert_eq!(black.exact_fraction, Some(0.2));
    assert_eq!(black.near_weight, 0.625);
    assert_eq!(black.near_fraction, Some(1.0));

    let protected = measure(
        &image,
        &rendered,
        &MeasureSpec {
            region: Some(region(3)),
            ..spec.clone()
        },
        resources,
    )
    .unwrap();
    assert_eq!(protected.weight, 2.75);
    let black = protected.black.unwrap();
    assert_eq!(black.exact_fraction, Some(0.0));
    assert_eq!(black.near_fraction, Some(0.0));

    let zero = measure(
        &image,
        &rendered,
        &MeasureSpec {
            point: Some([0.5, 0.5]),
            ..spec.clone()
        },
        resources,
    )
    .unwrap();
    assert_eq!(zero.sample_count, 1);
    assert_eq!(zero.weight, 0.0);
    let black = zero.black.unwrap();
    assert_eq!(black.exact_fraction, None);
    assert_eq!(black.near_fraction, None);

    let linear = render(
        &image,
        &recipe,
        "base",
        &RenderSpec {
            profile: OutputProfile::LinearSrgb,
            ..RenderSpec::default()
        },
        resources,
    )
    .unwrap();
    let error = measure(&image, &linear, &spec, resources).unwrap_err();
    assert_eq!(
        error.field.as_deref(),
        Some("measurement.black_threshold_srgb8")
    );
}

#[test]
fn capture_saturation_counts_only_active_bayer_sites_at_their_own_threshold() {
    let mut image = raster(2, 2, 1, vec![]);
    image.info.interpretation.domain = InputDomain::Raw;
    image.pixels = DecodedPixels::Raw(RawPlane {
        samples: vec![1000, 90, 20, 1000, 100, 120],
        width: 3,
        height: 2,
        active_area: [1, 0, 3, 2],
        layout: RawLayout::Bayer([0, 1, 1, 2]),
        black_levels: [0.0; 3],
        white_levels: [120.0; 3],
        bayer_black_levels: None,
        bayer_white_levels: Some([100.0, 90.0, 130.0, 100.0]),
        as_shot_wb: [1.0; 3],
        camera_to_xyz: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    });
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let rendered = render(
        &image,
        &baseline(&image),
        "raw",
        &RenderSpec::default(),
        resources,
    )
    .unwrap();
    let m = measure(
        &image,
        &rendered,
        &MeasureSpec {
            stage: MeasureStage::Capture,
            ..MeasureSpec::default()
        },
        resources,
    )
    .unwrap();
    assert_eq!(m.sample_count, 4);
    assert_eq!(m.channels[0].clipped_fraction, Some(0.0));
    assert_eq!(m.channels[1].thresholds, [90.0, 130.0]);
    assert_eq!(m.channels[1].clipped_fraction, Some(0.5));
    assert_eq!(m.channels[2].clipped_fraction, Some(1.0));
}

#[test]
fn differing_geometry_requires_a_common_frame_and_can_align_exact_rotations() {
    let source = raster(
        3,
        2,
        1,
        (0..6).map(|i| [i as f32 / 8.0, 0.0, 0.0, 1.0]).collect(),
    );
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let recipe = baseline(&source);
    let rotated = recipe
        .patch(&[insert("rotate", "rotate", json!({"degrees": 90}), None)])
        .unwrap();
    let left = render(&source, &recipe, "base", &working(), resources).unwrap();
    let right = render(&source, &rotated, "rotated", &working(), resources).unwrap();
    assert_eq!(
        compare(&left, &right, None, 1.0).unwrap_err().code,
        "frame_mismatch"
    );
    let aligned = compare(&left, &right, Some(&left.frame), 1.0).unwrap();
    assert_eq!(aligned.sample_count, 6);
    assert_eq!(aligned.left, aligned.right);
    assert_eq!(aligned.channels[0].maximum_absolute_difference, Some(0.0));
}

#[test]
fn luminance_range_replays_its_named_developed_stage_and_combines_numerically() {
    let source = raster(3, 1, 1, vec![[0.25, 0.25, 0.25, 1.0]; 3]);
    let base = baseline(&source);
    let upstream = base
        .patch(&[insert("lift", "exposure", json!({"ev": 3}), None)])
        .unwrap();
    let recipes = BTreeMap::from([("upstream".into(), upstream)]);
    let rasters = BTreeMap::new();
    let masks = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let full = render(&source, &base, "base", &working(), resources).unwrap();
    let bright = create_mask(
        &full.frame,
        MaskKind::LuminanceRange {
            min: 1.5,
            max: 2.5,
            feather: 0.0,
            upstream_revision: "upstream".into(),
        },
    )
    .unwrap();
    let gradient = create_mask(
        &full.frame,
        MaskKind::Gradient {
            start: [0.5, 0.5],
            end: [2.5, 0.5],
        },
    )
    .unwrap();
    let combined = create_mask(
        &full.frame,
        MaskKind::Combine {
            operation: MaskOperation::Subtract,
            left: bright.id.clone(),
            right: gradient.id.clone(),
        },
    )
    .unwrap();
    let combined_id = combined.id.clone();
    let masks = [bright, gradient, combined]
        .into_iter()
        .map(|mask| (mask.id.clone(), mask))
        .collect();
    let result = render(
        &source,
        &base,
        "base",
        &RenderSpec {
            coverage: Some(combined_id),
            ..RenderSpec::default()
        },
        MaskResources {
            masks: &masks,
            ..resources
        },
    )
    .unwrap();
    assert_eq!(
        result.pixels,
        [
            [1.0, 1.0, 1.0, 1.0],
            [0.5, 0.5, 0.5, 1.0],
            [0.0, 0.0, 0.0, 1.0]
        ]
    );
}

#[test]
fn working_adjustments_have_neutral_defaults_and_preserve_curve_headroom() {
    let values = [-0.25, 0.125, 0.5, 0.75, 1.25];
    let image = raster(
        5,
        1,
        1,
        values.map(|value| [value, value, value, 1.0]).to_vec(),
    );
    let base = baseline(&image);
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let kinds = [
        "exposure",
        "black_white_points",
        "tone_curve",
        "luminance_curve",
        "contrast",
        "saturation",
        "hue",
        "hue_grade",
        "rgb_matrix",
        "denoise",
    ];
    let defaults = kinds.map(|kind| insert(kind, kind, json!({}), None));
    let identity = base.patch(&defaults).unwrap();
    let baseline = render(&image, &base, "base", &working(), resources).unwrap();
    let neutral = render(&image, &identity, "neutral", &working(), resources).unwrap();
    assert_eq!(neutral.pixels, baseline.pixels);

    let curve = base
        .patch(&[insert(
            "curve",
            "tone_curve",
            json!({
                "points": [[0, 0.125], [0.5, 0.25], [1, 0.75]]
            }),
            None,
        )])
        .unwrap();
    let curved = render(&image, &curve, "curved", &working(), resources).unwrap();
    assert_eq!(
        curved
            .pixels
            .iter()
            .map(|pixel| pixel[0])
            .collect::<Vec<_>>(),
        [-0.125, 0.15625, 0.25, 0.5, 1.0]
    );
    assert!(curved.pixels.iter().all(|pixel| pixel[3] == 1.0));

    let error = base
        .patch(&[
            insert("good", "contrast", json!({"factor": 2}), None),
            insert(
                "bad",
                "tone_curve",
                json!({"points": [[0, 0], [0.5, 0.25], [0.5, 0.5], [1, 1]]}),
                None,
            ),
        ])
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("params.points"));
    assert_eq!(error.node_id.as_deref(), Some("bad"));
    assert!(base.operations.is_empty());
}

#[test]
fn box_denoise_excludes_transparency_and_truncates_at_source_edges() {
    let image = raster(
        4,
        1,
        1,
        vec![
            [0.25, 0.25, 0.25, 1.0],
            [2.0, 2.0, 2.0, 0.0],
            [0.75, 0.75, 0.75, 0.5],
            [0.25, 0.25, 0.25, 1.0],
        ],
    );
    let recipe = baseline(&image)
        .patch(&[insert(
            "denoise",
            "denoise",
            json!({"amount": 1, "radius": 2}),
            None,
        )])
        .unwrap();
    let masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let pixels = render(
        &image,
        &recipe,
        "denoised",
        &working(),
        MaskResources {
            masks: &masks,
            rasters: &rasters,
            recipes: &recipes,
        },
    )
    .unwrap()
    .pixels;
    assert_eq!(pixels[0], [5.0 / 12.0, 5.0 / 12.0, 5.0 / 12.0, 1.0]);
    assert_eq!(pixels[1], [2.0, 2.0, 2.0, 0.0]);
    assert_eq!(pixels[2], [0.35, 0.35, 0.35, 0.5]);
    assert_eq!(pixels[3], [5.0 / 12.0, 5.0 / 12.0, 5.0 / 12.0, 1.0]);
}

#[test]
fn raw_highlight_reconstruction_uses_unclipped_channels_and_preserves_full_clipping() {
    let mut image = raster(3, 1, 1, vec![]);
    image.info.interpretation.domain = InputDomain::Raw;
    image.pixels = DecodedPixels::Raw(RawPlane {
        samples: vec![100, 50, 75, 80, 50, 75, 100, 100, 100],
        width: 3,
        height: 1,
        active_area: [0, 0, 3, 1],
        layout: RawLayout::LinearRgb,
        black_levels: [0.0; 3],
        white_levels: [100.0; 3],
        bayer_black_levels: None,
        bayer_white_levels: None,
        as_shot_wb: [1.0, 2.0, 1.0],
        camera_to_xyz: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    });
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let base = baseline(&image);
    let recipe = base
        .patch(&[insert(
            "recover",
            "highlight_reconstruction",
            json!({}),
            None,
        )])
        .unwrap();
    let before = render(&image, &base, "base", &working(), resources).unwrap();
    let recovered = render(&image, &recipe, "recovered", &working(), resources).unwrap();
    let expected_red = 3.240_454_2 * 0.875 - 1.537_138_5 - 0.498_531_4 * 0.75;
    assert!((recovered.pixels[0][0] - expected_red).abs() < 0.000_001);
    assert_ne!(recovered.pixels[0], before.pixels[0]);
    assert_eq!(recovered.pixels[1..], before.pixels[1..]);
}

#[test]
fn heal_transfers_detail_while_clone_transfers_the_sampled_value() {
    let image = raster(
        7,
        1,
        1,
        [0.25, 0.625, 0.25, 0.0, 0.125, 0.125, 0.125]
            .map(|value| [value, value, value, 1.0])
            .to_vec(),
    );
    let base = baseline(&image);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let params = json!({
        "frame": "source", "source": [1.5, 0.5], "target": [5.5, 0.5],
        "radius": 0.5, "sample_revision": "upstream"
    });
    let cloned = base
        .patch(&[insert("repair", "clone", params.clone(), None)])
        .unwrap();
    let healed = base
        .patch(&[insert("repair", "heal", params, None)])
        .unwrap();
    let cloned = render(&image, &cloned, "cloned", &working(), resources).unwrap();
    let healed = render(&image, &healed, "healed", &working(), resources).unwrap();
    assert_eq!(cloned.pixels[5], [0.625, 0.625, 0.625, 1.0]);
    assert_eq!(healed.pixels[5], [0.375, 0.375, 0.375, 1.0]);
    assert_eq!(cloned.pixels[4], healed.pixels[4]);
}

#[test]
fn remove_replays_with_auxiliary_masks_before_geometry() {
    let (width, height) = (34, 26);
    let clean = [0.25, 0.5, 0.75, 1.0];
    let blemish = [0.8, 0.1, 0.2, 0.5];
    let mut source = vec![clean; (width * height) as usize];
    for y in 11..15 {
        for x in 13..19 {
            source[(y * width + x) as usize] = blemish;
        }
    }
    let image = raster(width, height, 1, source.clone());
    let base = baseline(&image);
    let no_masks = BTreeMap::new();
    let no_rasters = BTreeMap::new();
    let recipes = BTreeMap::from([("base".into(), base.clone())]);
    let frame = render(
        &image,
        &base,
        "base",
        &working(),
        MaskResources {
            masks: &no_masks,
            rasters: &no_rasters,
            recipes: &recipes,
        },
    )
    .unwrap()
    .frame;
    let rectangle = |x, y, width, height| {
        create_mask(
            &frame,
            MaskKind::Rectangle {
                x,
                y,
                width,
                height,
                feather: 0.0,
            },
        )
        .unwrap()
    };
    let target = rectangle(13.0, 11.0, 6.0, 4.0);
    let protection = rectangle(15.0, 12.0, 1.0, 1.0);
    let sampling = create_mask(
        &frame,
        MaskKind::LuminanceRange {
            upstream_revision: "base".into(),
            min: 0.35,
            max: 0.6,
            feather: 0.0,
        },
    )
    .unwrap();
    let recipe = base
        .patch(&[insert(
            "remove-blemish",
            "remove",
            json!({
                "sampling_mask": sampling.id,
                "protection_mask": protection.id,
                "guides": [[[9.5, 12.5], [22.5, 12.5]]],
                "grain": 0
            }),
            Some(target.id.clone()),
        )])
        .unwrap();
    let masks = [target, sampling.clone(), protection]
        .into_iter()
        .map(|mask| (mask.id.clone(), mask))
        .collect::<BTreeMap<_, _>>();
    let resources = MaskResources {
        masks: &masks,
        rasters: &no_rasters,
        recipes: &recipes,
    };
    let painted = render(&image, &recipe, "painted", &working(), resources).unwrap();
    for (index, pixel) in painted.pixels.iter().copied().enumerate() {
        let (x, y) = (index as u32 % width, index as u32 / width);
        if source[index] == blemish && (x, y) != (15, 12) {
            assert_eq!(pixel, [clean[0], clean[1], clean[2], blemish[3]]);
        } else {
            assert_eq!(pixel, source[index]);
        }
    }

    let mut incomplete_masks = masks.clone();
    incomplete_masks.remove(&sampling.id);
    let error = render(
        &image,
        &recipe,
        "painted",
        &working(),
        MaskResources {
            masks: &incomplete_masks,
            ..resources
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "mask_not_found");

    let cropped = recipe
        .patch(&[insert(
            "crop",
            "crop",
            json!({"x": 9, "y": 8, "width": 14, "height": 11}),
            None,
        )])
        .unwrap();
    let replay: Recipe = serde_json::from_slice(&serde_json::to_vec(&cropped).unwrap()).unwrap();
    let rendered = render(&image, &replay, "cropped", &working(), resources).unwrap();
    let expected = painted
        .pixels
        .chunks_exact(width as usize)
        .skip(8)
        .take(11)
        .flat_map(|row| row[9..23].iter().copied())
        .collect::<Vec<_>>();
    assert_eq!(rendered.pixels, expected);
}

#[test]
fn color_adjustments_match_reference_patches_and_the_view_clips() {
    let image = raster(1, 1, 1, vec![[0.25, 0.5, 0.75, 0.5]]);
    let base = baseline(&image);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    for (kind, parameters, expected) in [
        (
            "black_white_points",
            json!({"black": 0.25, "white": 0.75}),
            [0.0, 0.5, 1.0],
        ),
        ("contrast", json!({"factor": 2}), [0.0, 0.5, 1.0]),
        ("saturation", json!({"factor": 0}), [0.4649; 3]),
        ("hue", json!({"degrees": 180}), [0.6798, 0.4298, 0.1798]),
        (
            "monochrome",
            json!({"red": 1, "green": 0, "blue": 0}),
            [0.25; 3],
        ),
    ] {
        let recipe = base.patch(&[insert(kind, kind, parameters, None)]).unwrap();
        let pixel = render(&image, &recipe, kind, &working(), resources)
            .unwrap()
            .pixels[0];
        for (channel, expected) in pixel[..3].iter().zip(expected) {
            assert!((channel - expected).abs() < 1e-6, "{kind}: {pixel:?}");
        }
        assert_eq!(pixel[3], 0.5);
    }

    let exposed = base
        .patch(&[insert("lift", "exposure", json!({"ev": 1}), None)])
        .unwrap();
    let working_pixel = render(&image, &exposed, "bright", &working(), resources)
        .unwrap()
        .pixels[0];
    let output = render(
        &image,
        &exposed,
        "bright",
        &RenderSpec {
            profile: OutputProfile::LinearSrgb,
            ..RenderSpec::default()
        },
        resources,
    )
    .unwrap();
    assert_eq!(working_pixel, [0.5, 1.0, 1.5, 0.5]);
    assert_eq!(output.pixels[0], [0.5, 1.0, 1.0, 0.5]);
    let error = base
        .patch(&[insert(
            "recover",
            "highlight_reconstruction",
            json!({}),
            None,
        )])
        .unwrap_err();
    assert_eq!(error.code, "unsupported_operation");
    assert_eq!(error.field.as_deref(), Some("type"));
    assert_eq!(error.node_id.as_deref(), Some("recover"));
}
