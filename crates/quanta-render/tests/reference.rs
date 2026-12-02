use std::collections::BTreeMap;

use quanta_core::{
    Alpha, CanvasGeometry, Edit, InputDomain, Interpretation, MaskKind, MaskOperation, Node,
    Recipe, Rect, SourceIdentity, Transfer,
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
fn dehaze_preserves_skyline_edges_and_protects_neutral_shadows() {
    let width = 80;
    let height = 17;
    let image = raster(
        width,
        height,
        1,
        (0..width * height)
            .map(|i| match i % width {
                0..40 => [0.52, 0.59, 0.66, 1.0],
                40..65 => [0.24, 0.24, 0.24, 1.0],
                65..79 => [0.07, 0.07, 0.07, 0.6],
                _ => [0.9, 0.9, 0.9, 0.0],
            })
            .collect(),
    );
    let base = baseline(&image);
    let render_dehaze = |edge, shadow| {
        let recipe = base
            .patch(&[insert(
                "haze",
                "dehaze",
                json!({
                    "amount": 0.85, "atmospheric_light": [0.65, 0.8, 0.95], "radius": 12,
                    "edge_protection": edge, "shadow_protection": shadow
                }),
                None,
            )])
            .unwrap();
        let resources = MaskResources {
            masks: &BTreeMap::new(),
            rasters: &BTreeMap::new(),
            recipes: &BTreeMap::new(),
        };
        render(&image, &recipe, "haze", &working(), resources)
            .unwrap()
            .pixels
    };
    let guarded = render_dehaze(1.0, 1.0);
    assert_eq!(guarded[25], guarded[39]);
    assert_eq!(guarded[40], guarded[52]);
    let unguarded = render_dehaze(0.0, 1.0);
    assert!((unguarded[39][0] - unguarded[25][0]).abs() > 0.01);
    assert!((unguarded[40][0] - unguarded[52][0]).abs() > 0.01);
    let colored = render_dehaze(1.0, 0.0);
    assert!(
        (guarded[77][0] - guarded[77][2]).abs() < (colored[77][0] - colored[77][2]).abs() * 0.1
    );
    assert_eq!(guarded[77][3], 0.6);
    assert_eq!(guarded[79], [0.9, 0.9, 0.9, 0.0]);
    let far_change = 0.52 - guarded[25][0];
    let near_change = 0.07 - guarded[77][0];
    assert!(far_change > near_change * 4.0);
}

#[test]
fn dehaze_estimates_atmosphere_from_the_upstream_grid_and_respects_masks_and_regions() {
    let (width, height) = (48, 8);
    let image = raster(
        width,
        height,
        1,
        (0..width * height)
            .map(|i| match i % width {
                4..14 => [0.68, 0.74, 0.83, 1.0],
                20 => [1.0, 1.0, 1.0, 0.0],
                25 if i / width == 4 => [1.0, 1.0, 1.0, 1.0],
                _ => [0.25, 0.28, 0.31, 1.0],
            })
            .collect(),
    );
    let base = baseline(&image);
    let empty_resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let base_render = render(&image, &base, "base", &working(), empty_resources).unwrap();
    let mask = create_mask(
        &base_render.frame,
        MaskKind::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 24.0,
            height: 8.0,
            feather: 0.0,
        },
    )
    .unwrap();
    let mask_id = mask.id.clone();
    let masks = BTreeMap::from([(mask_id.clone(), mask)]);
    let resources = MaskResources {
        masks: &masks,
        ..empty_resources
    };
    let recipe = base
        .patch(&[
            insert("exposure", "exposure", json!({"ev": -1}), None),
            insert("haze", "dehaze", json!({"amount": 1}), Some(mask_id)),
        ])
        .unwrap();
    let compiled = quanta_render::compile(&recipe, "haze", &working(), resources).unwrap();
    let dehaze = compiled
        .graph()
        .nodes
        .values()
        .find(|node| node.operation == "dehaze")
        .unwrap();
    assert_eq!(dehaze.kernel, quanta_render::KernelClass::Nonlocal);
    assert!(dehaze.inputs.iter().any(|input| input.role == "mask"));
    let inspection = compiled.inspect_dehaze(&image, "haze", None).unwrap();
    assert!(matches!(
        inspection.method,
        quanta_render::AtmosphericLightMethod::Estimated
    ));
    let estimated = inspection.atmospheric_light.unwrap();
    for (value, expected) in estimated.into_iter().zip([0.34, 0.37, 0.415]) {
        assert!((value - expected).abs() < 1.0e-6);
    }
    let full = compiled.execute(&image, None).unwrap();
    assert!(full.pixels[17][0] < 0.12);
    assert_eq!(full.pixels[29], [0.125, 0.14, 0.155, 1.0]);
    let region = RenderSpec {
        region: Some(Rect {
            x: 16,
            y: 3,
            width: 16,
            height: 1,
        }),
        ..working()
    };
    let regional = quanta_render::compile(&recipe, "haze", &region, resources).unwrap();
    assert!(matches!(
        regional.physical_plan().source_traversal,
        quanta_render::SourceTraversal::FullGrid
    ));
    assert_eq!(
        regional.execute(&image, None).unwrap().pixels,
        full.pixels[160..176]
    );

    let with_override = recipe
        .patch(&[Edit::Set {
            node_id: "haze".into(),
            params: BTreeMap::from([("atmospheric_light".into(), json!([0.6, 0.7, 0.8]))]),
        }])
        .unwrap();
    let overridden =
        quanta_render::compile(&with_override, "override", &working(), resources).unwrap();
    let dehaze = overridden
        .graph()
        .nodes
        .values()
        .find(|node| node.operation == "dehaze")
        .unwrap();
    assert_eq!(dehaze.kernel, quanta_render::KernelClass::Neighborhood);
    let inspection = overridden.inspect_dehaze(&image, "haze", None).unwrap();
    assert!(matches!(
        inspection.method,
        quanta_render::AtmosphericLightMethod::Override
    ));
    assert_eq!(inspection.atmospheric_light, Some([0.6, 0.7, 0.8]));
    assert_ne!(
        overridden.execute(&image, None).unwrap().pixels[17],
        full.pixels[17]
    );
    let reset = with_override
        .patch(&[Edit::Set {
            node_id: "haze".into(),
            params: BTreeMap::from([("atmospheric_light".into(), Value::Null)]),
        }])
        .unwrap();
    assert_eq!(reset.digest(), recipe.digest());
    assert!(
        recipe
            .patch(&[Edit::Set {
                node_id: "haze".into(),
                params: BTreeMap::from([("atmospheric_light".into(), json!([0.0, 1.0, 1.0]))]),
            }])
            .is_err()
    );
}

#[test]
fn filmic_rgb_replaces_the_view_and_only_changes_output_actions() {
    let image = raster(
        4,
        1,
        1,
        vec![
            [0.18, 0.18, 0.18, 0.5],
            [1.1, 1.1, 1.1, 0.75],
            [1.7, 1.7, 1.7, 1.0],
            [2.3, 2.3, 2.3, 1.0],
        ],
    );
    let base = baseline(&image);
    let filmic = base
        .patch(&[insert("filmic", "filmic_rgb", json!({}), None)])
        .unwrap();
    let expanded = &filmic.operations[0].params;
    assert_eq!(expanded["white_ev"], json!(4.0));
    let more_headroom = filmic
        .patch(&[Edit::Set {
            node_id: "filmic".into(),
            params: BTreeMap::from([("white_ev".into(), json!(6.0))]),
        }])
        .unwrap();
    let removed = filmic
        .patch(&[Edit::Remove {
            node_id: "filmic".into(),
        }])
        .unwrap();
    assert_eq!(removed.digest(), base.digest());
    assert!(
        filmic
            .patch(&[insert("duplicate", "filmic_rgb", json!({}), None)])
            .is_err()
    );
    assert!(
        base.patch(&[insert(
            "masked",
            "filmic_rgb",
            json!({}),
            Some("mask".into())
        )])
        .is_err()
    );
    assert!(
        base.patch(&[insert("bad", "filmic_rgb", json!({"white_ev": 0}), None)])
            .is_err()
    );
    let mut display_image = image.clone();
    display_image.info.interpretation.domain = InputDomain::DisplayReferred;
    assert!(
        baseline(&display_image)
            .patch(&[insert("filmic", "filmic_rgb", json!({}), None)])
            .is_err()
    );

    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let linear = RenderSpec {
        profile: OutputProfile::LinearSrgb,
        ..Default::default()
    };
    let base_output = quanta_render::compile(&base, "base", &linear, resources).unwrap();
    let filmic_output = quanta_render::compile(&filmic, "filmic", &linear, resources).unwrap();
    let changed_output =
        quanta_render::compile(&more_headroom, "headroom", &linear, resources).unwrap();
    assert_ne!(base_output.action_key(), filmic_output.action_key());
    assert_ne!(filmic_output.action_key(), changed_output.action_key());
    let base_pixels = base_output.execute(&image, None).unwrap().pixels;
    assert_eq!(base_pixels[1][0], 1.0);
    assert_eq!(base_pixels[2][0], 1.0);
    let result = filmic_output.execute(&image, None).unwrap();
    assert_eq!(result.settings.view, "filmic-rgb-v1");
    assert_eq!(result.settings.filmic_rgb.unwrap().white_ev, 4.0);
    assert_eq!(result.pixels[0], [0.18, 0.18, 0.18, 0.5]);
    assert_eq!(result.pixels[1][3], 0.75);
    assert!(result.pixels[1][0] < result.pixels[2][0]);
    assert!(result.pixels[2][0] < result.pixels[3][0] && result.pixels[3][0] < 1.0);
    assert!(changed_output.execute(&image, None).unwrap().pixels[2][0] < result.pixels[2][0]);
    let region = RenderSpec {
        region: Some(Rect {
            x: 1,
            y: 0,
            width: 2,
            height: 1,
        }),
        ..linear
    };
    assert_eq!(
        render(&image, &filmic, "filmic", &region, resources)
            .unwrap()
            .pixels,
        result.pixels[1..3]
    );

    let base_working = quanta_render::compile(&base, "base", &working(), resources).unwrap();
    let filmic_working = quanta_render::compile(&filmic, "filmic", &working(), resources).unwrap();
    assert_eq!(base_working.action_key(), filmic_working.action_key());
    assert_eq!(
        filmic_working.execute(&image, None).unwrap().pixels[2][0],
        1.7
    );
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
}

#[test]
fn display_luminance_and_retouch_sample_linear_retained_pixels() {
    let mut image = raster(2, 1, 1, vec![[0.25, 0.25, 0.25, 1.0], [0.5, 0.5, 0.5, 1.0]]);
    image.info.interpretation.domain = InputDomain::DisplayReferred;
    image.info.interpretation.transfer = Transfer::Srgb;
    let recipe = baseline(&image);
    let recipes = BTreeMap::from([("sample".into(), recipe.clone())]);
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
            upstream_revision: "sample".into(),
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
                "radius": 0.5, "sample_revision": "sample"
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
        xtrans_black_levels: None,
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
        xtrans_black_levels: None,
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
        "rgb_curves",
        "contrast",
        "saturation",
        "hue",
        "hue_grade",
        "selective_color",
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
fn independent_rgb_curves_keep_unedited_channels_and_blend_mask_coverage() {
    let pixels = vec![[-0.25, 0.5, 1.25, 0.75]; 3];
    let image = raster(3, 1, 1, pixels.clone());
    let base = baseline(&image);
    let mut masks = BTreeMap::new();
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let original = render(
        &image,
        &base,
        "base",
        &working(),
        MaskResources {
            masks: &masks,
            rasters: &rasters,
            recipes: &recipes,
        },
    )
    .unwrap();
    let mask = create_mask(
        &original.frame,
        MaskKind::Gradient {
            start: [0.5, 0.5],
            end: [2.5, 0.5],
        },
    )
    .unwrap();
    let edited = base
        .patch(&[insert(
            "curves",
            "rgb_curves",
            json!({
                "red": [[0, 0.125], [1, 1]],
                "blue": [[0, 0], [1, 0.75]],
            }),
            Some(mask.id.clone()),
        )])
        .unwrap();
    masks.insert(mask.id.clone(), mask);
    let result = render(
        &image,
        &edited,
        "curves",
        &working(),
        MaskResources {
            masks: &masks,
            rasters: &rasters,
            recipes: &recipes,
        },
    )
    .unwrap();
    assert_eq!(
        result.pixels,
        [
            pixels[0],
            [-0.1875, 0.5, 1.125, 0.75],
            [-0.125, 0.5, 1.0, 0.75],
        ]
    );
}

#[test]
fn simultaneous_color_anchors_recolor_fabric_and_hold_nearby_logo() {
    const FABRIC: [f32; 3] = [0.0625, 0.1875, 0.5];
    const LOGO: [f32; 3] = [0.09375, 0.1875, 0.5];
    const TARGET: [f32; 3] = [0.03125, 0.3125, 0.625];
    let rgba = |[r, g, b]: [f32; 3]| [r, g, b, 0.75];
    let mut pixels = vec![
        rgba(FABRIC),
        rgba(LOGO),
        rgba(TARGET),
        rgba([0.2, 0.2, 0.2]),
        rgba([0.2, 0.2001, 0.2]),
        rgba([0.8, 0.1, 0.02]),
    ];
    let transition = 256;
    pixels.extend((0..=transition).map(|index| {
        let t = index as f32 / transition as f32;
        rgba([FABRIC[0] + t * (LOGO[0] - FABRIC[0]), FABRIC[1], FABRIC[2]])
    }));
    let image = raster(pixels.len() as u32, 1, 1, pixels.clone());
    let base = baseline(&image);
    let moving = json!({"source": FABRIC, "target": TARGET, "radius": 0.12});
    let hold_logo = json!({"source": LOGO, "target": LOGO, "radius": 0.08});
    let hold_target = json!({"source": TARGET, "target": TARGET, "radius": 0.08});
    let render_anchors = |anchors: Value, strength| {
        let edited = base
            .patch(&[insert(
                "colors",
                "selective_color",
                json!({
                    "anchors": anchors,
                    "strength": strength,
                }),
                None,
            )])
            .unwrap();
        render(
            &image,
            &edited,
            "colors",
            &working(),
            MaskResources {
                masks: &BTreeMap::new(),
                rasters: &BTreeMap::new(),
                recipes: &BTreeMap::new(),
            },
        )
        .unwrap()
        .pixels
    };
    let unprotected = render_anchors(json!([moving]), 1.0);
    assert!((unprotected[1][1] - LOGO[1]).abs() > 0.08);
    let result = render_anchors(json!([moving, hold_logo, hold_target]), 1.0);
    assert_eq!(result[0], rgba(TARGET));
    assert_eq!(result[1..6], pixels[1..6]);
    assert_eq!(
        result,
        render_anchors(json!([hold_target, hold_logo, moving]), 1.0)
    );
    assert_eq!(
        render_anchors(json!([moving]), 0.5)[0],
        rgba([0.046875, 0.25, 0.5625])
    );
    assert!(
        result[6..]
            .windows(2)
            .all(|pair| (pair[1][1] - pair[0][1]).abs() < 0.002)
    );
    assert!(result.iter().all(|pixel| pixel[3] == 0.75));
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
fn edge_aware_denoise_controls_luminance_and_chroma_independently() {
    let weights = [0.2126_f32, 0.7152, 0.0722];
    let luma = |pixel: [f32; 4]| {
        pixel[..3]
            .iter()
            .zip(weights)
            .map(|(c, w)| c * w)
            .sum::<f32>()
    };
    let noisy = |index: usize| {
        let y = [0.08, 0.09][index % 2];
        let r = [0.02, -0.02][index % 2];
        [y + r, y - r * weights[0] / weights[1], y, 1.0]
    };
    let source = (0..48)
        .map(|x| match x {
            0..=18 => noisy(x),
            19 => [20.0, 0.0, 8.0, 0.0],
            20..=25 => [0.08, 0.08, 0.08, 1.0],
            _ => [0.9, 0.9, 0.9, 0.5],
        })
        .collect::<Vec<_>>();
    let image = raster(48, 1, 1, source.clone());
    let base = baseline(&image);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let render_noise = |params: Value| {
        let Edit::Insert { mut node, after } = insert("noise", "denoise", params, None) else {
            unreachable!()
        };
        node.version = 2;
        let recipe = base.patch(&[Edit::Insert { node, after }]).unwrap();
        render(&image, &recipe, "noise", &working(), resources)
            .unwrap()
            .pixels
    };
    assert_eq!(render_noise(json!({})), source);
    let chroma = render_noise(json!({"chroma": 1, "chroma_threshold": 0.25}));
    let luminance = render_noise(json!({"luminance": 1}));
    let source_variation = (luma(source[9]) - luma(source[8])).abs();
    let filtered_variation = (luma(luminance[9]) - luma(luminance[8])).abs();
    assert!(filtered_variation < 0.45 * source_variation);
    assert!((luminance[8][0] / luminance[8][2] - source[8][0] / source[8][2]).abs() < 1e-6);
    for (original, filtered) in source.iter().zip(&chroma) {
        assert!((luma(*original) - luma(*filtered)).abs() < 1e-6);
        assert_eq!(original[3], filtered[3]);
    }
    assert!((chroma[8][0] - chroma[8][2]).abs() < 0.01);
    assert_eq!(&luminance[22..], &source[22..]);
    assert_eq!(chroma[19], source[19]);
    assert_eq!(&chroma[22..], &source[22..]);
}

#[test]
fn detail_bands_distinguish_fine_from_broad_structure_and_hold_strong_edges() {
    let source = (0..256)
        .map(|x| {
            let y = match x {
                0..=95 => [0.19, 0.21][x % 2],
                96..=191 => 0.4 + 0.04 * (x as f32 * std::f32::consts::TAU / 32.0).cos(),
                192..=223 => 0.82,
                _ => 0.12,
            };
            [y, y, y, 1.0]
        })
        .collect::<Vec<_>>();
    let image = raster(256, 1, 1, source.clone());
    let base = baseline(&image);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let adjust = |kind, amount| {
        let recipe = base
            .patch(&[insert(kind, kind, json!({"amount": amount}), None)])
            .unwrap();
        let full = render(&image, &recipe, kind, &working(), resources).unwrap();
        let region = RenderSpec {
            region: Some(Rect {
                x: 112,
                y: 0,
                width: 32,
                height: 1,
            }),
            ..working()
        };
        let crop = render(&image, &recipe, kind, &region, resources).unwrap();
        assert_eq!(crop.pixels, full.pixels[112..144]);
        full.pixels
    };
    let fine = adjust("texture", 1.0);
    let soft = adjust("texture", -1.0);
    let broad = adjust("local_contrast", 1.0);
    assert_eq!(&broad[32..64], &source[32..64]);
    assert!((fine[49][0] - fine[48][0]) > 0.025);
    assert!((soft[49][0] - soft[48][0]).abs() < 0.005);
    assert!(broad[128][0] - source[128][0] > 0.01);
    assert!((fine[128][0] - source[128][0]).abs() < 0.001);
    assert_eq!(&broad[192..], &source[192..]);
    assert_eq!(broad, adjust("local_contrast", 1.0));
}

#[test]
fn gaussian_blur_matches_masked_alpha_weighted_convolution_at_edges_and_interior() {
    let (width, height) = (5, 11);
    let source: Vec<_> = (0..width * height)
        .map(|i| {
            let alpha = [1.0, 0.0, 0.5][i % 3];
            [i as f32 / 16.0 - 1.0, 0.75, 2.0 - i as f32 / 32.0, alpha]
        })
        .collect();
    let image = raster(width as u32, height as u32, 1, source.clone());
    let base = baseline(&image);
    let masks = BTreeMap::new();
    let resources = MaskResources {
        masks: &masks,
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let initial = render(&image, &base, "base", &working(), resources).unwrap();
    let gradient = create_mask(
        &initial.frame,
        MaskKind::Gradient {
            start: [0.5, 0.5],
            end: [4.5, 0.5],
        },
    )
    .unwrap();
    let recipe = base
        .patch(&[insert(
            "soften",
            "blur",
            json!({"sigma": 1}),
            Some(gradient.id.clone()),
        )])
        .unwrap();
    let masks = BTreeMap::from([(gradient.id.clone(), gradient)]);
    let resources = MaskResources {
        masks: &masks,
        ..resources
    };
    let actual = render(&image, &recipe, "blurred", &working(), resources).unwrap();

    for (index, (&out, &original)) in actual.pixels.iter().zip(&source).enumerate() {
        let (x, y) = (index % width, index / width);
        assert_eq!(out[3], original[3]);
        if x == 0 || original[3] == 0.0 {
            assert_eq!(out, original);
            continue;
        }
        let mut total = 0.0;
        let mut rgb = [0.0; 3];
        for (sample_index, sample) in source.iter().enumerate() {
            let dx = x.abs_diff(sample_index % width);
            let dy = y.abs_diff(sample_index / width);
            if dx <= 3 && dy <= 3 {
                let weight = (-0.5 * (dx * dx + dy * dy) as f64).exp() * f64::from(sample[3]);
                total += weight;
                for (channel, sample) in rgb.iter_mut().zip(sample) {
                    *channel += weight * f64::from(*sample);
                }
            }
        }
        let coverage = x as f64 / (width - 1) as f64;
        for channel in 0..3 {
            let base = f64::from(original[channel]);
            let expected = base + coverage * (rgb[channel] / total - base);
            assert!((f64::from(out[channel]) - expected).abs() < 2e-7);
        }
    }

    let zero = base
        .patch(&[insert("identity", "blur", json!({"sigma": 0}), None)])
        .unwrap();
    let unchanged = render(&image, &zero, "zero", &working(), resources).unwrap();
    assert_eq!(unchanged.pixels, initial.pixels);
    assert!(
        base.patch(&[insert("invalid", "blur", json!({"sigma": 33}), None)])
            .is_err()
    );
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
        xtrans_black_levels: None,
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

fn raw_chart(
    layout: RawLayout,
    width: u32,
    height: u32,
    scene: impl Fn(u32, u32) -> [f32; 3],
) -> DecodedImage {
    let mut image = raster(width, height, 1, vec![]);
    image.info.interpretation.domain = InputDomain::Raw;
    image.info.interpretation.alpha = Alpha::None;
    let mut samples = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let encode = |value: f32| (value.clamp(0.0, 1.0) * 16_000.0).round() as u16 + 64;
            let rgb = scene(x, y);
            if let Some(c) = layout.mosaic_channel(x, y) {
                samples.push(encode(rgb[c]));
            } else {
                samples.extend(rgb.map(encode));
            }
        }
    }
    image.pixels = DecodedPixels::Raw(RawPlane {
        samples,
        width,
        height,
        active_area: [0, 0, width, height],
        layout,
        black_levels: [64.0; 3],
        white_levels: [16_064.0; 3],
        bayer_black_levels: matches!(layout, RawLayout::Bayer(_)).then_some([64.0; 4]),
        bayer_white_levels: matches!(layout, RawLayout::Bayer(_)).then_some([16_064.0; 4]),
        xtrans_black_levels: matches!(layout, RawLayout::XTrans(_)).then_some([[64.0; 6]; 6]),
        as_shot_wb: [1.0; 3],
        camera_to_xyz: [
            [0.412_456_4, 0.357_576_1, 0.180_437_5],
            [0.212_672_9, 0.715_152_2, 0.072_175],
            [0.019_333_9, 0.119_192, 0.950_304_1],
        ],
    });
    image
}

#[test]
fn bayer_demosaic_preserves_fine_repeating_detail_and_suppresses_false_color() {
    let width = 72;
    let height = 64;
    let scene = |x, y| {
        let (thread, cross_thread) = if y < height / 2 { (x, y) } else { (y, x) };
        let primary = [0.18, 0.25, 0.72, 0.61, 0.4][(thread % 5) as usize];
        let weave = [0.0, 0.04, -0.03, 0.06, 0.02, -0.02][(cross_thread % 6) as usize];
        [primary + weave; 3]
    };
    let image = raw_chart(RawLayout::Bayer([2, 1, 1, 0]), width, height, scene);
    let base = baseline(&image);
    let edge_aware = base
        .patch(&[insert(
            "bayer",
            "demosaic",
            json!({"false_color_suppression": 0.0}),
            None,
        )])
        .unwrap();
    let suppressed = edge_aware
        .patch(&[Edit::Set {
            node_id: "bayer".into(),
            params: BTreeMap::from([("false_color_suppression".into(), json!(1.0))]),
        }])
        .unwrap();
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let errors = |recipe| {
        let rendered = render(&image, recipe, "chart", &working(), resources).unwrap();
        let mut color_error = 0.0;
        let mut detail_error = 0.0;
        for (i, pixel) in rendered.pixels.iter().enumerate() {
            let x = i as u32 % width;
            let y = i as u32 / width;
            if x < 4 || x + 4 >= width || y < 4 || y + 4 >= height || y.abs_diff(height / 2) < 4 {
                continue;
            }
            let avg = (pixel[0] + pixel[1] + pixel[2]) / 3.0;
            detail_error += (avg - scene(x, y)[0]).powi(2);
            color_error += pixel[..3].iter().map(|c| (c - avg).powi(2)).sum::<f32>();
        }
        (detail_error, color_error)
    };
    let (old_detail, old_color) = errors(&base);
    let (_, residual_color) = errors(&edge_aware);
    let (detail, color) = errors(&suppressed);
    assert!(detail < old_detail / 2.0, "{detail} vs {old_detail}");
    assert!(color < old_color / 2.0, "{color} vs {old_color}");
    assert!(color < residual_color, "{color} vs {residual_color}");
    let restored = suppressed
        .patch(&[Edit::Remove {
            node_id: "bayer".into(),
        }])
        .unwrap();
    assert_eq!(restored.digest(), base.digest());
    assert!(
        suppressed
            .patch(&[insert("second", "demosaic", json!({}), None)])
            .is_err()
    );
}

#[test]
fn bayer_demosaic_preserves_color_in_the_minimum_active_area() {
    let rgb = [0.73, 0.18, 0.39];
    let image = raw_chart(RawLayout::Bayer([1, 2, 0, 1]), 2, 2, |_, _| rgb);
    let recipe = baseline(&image)
        .patch(&[insert("bayer", "demosaic", json!({}), None)])
        .unwrap();
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let pixels = render(&image, &recipe, "minimum", &working(), resources)
        .unwrap()
        .pixels;
    for pixel in pixels {
        for (actual, expected) in pixel[..3].iter().zip(rgb) {
            assert!((actual - expected).abs() < 0.000_001, "{pixel:?}");
        }
    }
}

#[test]
fn neighboring_raw_colors_recover_magenta_stage_light_on_white_fabric() {
    let stage_light = |x: u32, _| {
        let intensity = match x {
            0..=2 => 0.35,
            3 | 4 => 0.48,
            5 => 0.56,
            6 => 0.62,
            7..=9 => 0.42,
            10..=12 => 0.46,
            _ => 2.0,
        };
        [2.25 * intensity, intensity, 2.1 * intensity]
    };
    for layout in [
        RawLayout::LinearRgb,
        RawLayout::Bayer([0, 1, 1, 2]),
        #[cfg(feature = "native")]
        RawLayout::XTrans([
            [1, 1, 0, 1, 1, 2],
            [1, 1, 2, 1, 1, 0],
            [2, 0, 1, 0, 2, 1],
            [1, 1, 2, 1, 1, 0],
            [1, 1, 0, 1, 1, 2],
            [0, 2, 1, 2, 0, 1],
        ]),
    ] {
        let image = raw_chart(layout, 28, 28, stage_light);
        let mut base = baseline(&image);
        if matches!(layout, RawLayout::Bayer(_)) {
            base = base
                .patch(&[insert("bayer", "demosaic", json!({}), None)])
                .unwrap();
        }
        let mut recovery = insert("recover", "highlight_reconstruction", json!({}), None);
        if let Edit::Insert { node, .. } = &mut recovery {
            node.version = 2;
        }
        let recovered = base.patch(&[recovery]).unwrap();
        let filmic = base
            .patch(&[insert("view", "filmic_rgb", json!({}), None)])
            .unwrap();
        let resources = MaskResources {
            masks: &BTreeMap::new(),
            rasters: &BTreeMap::new(),
            recipes: &BTreeMap::new(),
        };
        let original = render(&image, &base, "original", &working(), resources).unwrap();
        let improved = render(&image, &recovered, "reconstructed", &working(), resources).unwrap();
        let with_filmic = render(&image, &filmic, "filmic", &working(), resources).unwrap();
        let clipping = |rendered| {
            measure(
                &image,
                rendered,
                &MeasureSpec {
                    stage: MeasureStage::Capture,
                    region: Some(Rect {
                        x: 4,
                        y: 8,
                        width: 3,
                        height: 9,
                    }),
                    ..MeasureSpec::default()
                },
                resources,
            )
            .unwrap()
            .channels
            .map(|c| c.clipped_fraction)
        };
        assert_eq!(clipping(&original), [Some(1.0), Some(0.0), Some(1.0)]);
        assert_eq!(clipping(&original), clipping(&improved));
        let output = RenderSpec::default();
        let sdr = render(&image, &base, "original", &output, resources).unwrap();
        let filmic_sdr = render(&image, &filmic, "filmic", &output, resources).unwrap();
        assert_ne!(sdr.pixels, filmic_sdr.pixels);
        assert_eq!(original.pixels, with_filmic.pixels);
        let full_clip = 14 * 28 + 23;
        assert_eq!(original.pixels[full_clip], improved.pixels[full_clip]);
        let error = |pixels: &[[f32; 4]]| {
            (12..16)
                .flat_map(|y| {
                    (5..=6).map(move |x| {
                        let expected = stage_light(x, y);
                        pixels[(y * 28 + x) as usize][..3]
                            .iter()
                            .zip(expected)
                            .map(|(actual, expected)| (actual - expected).powi(2))
                            .sum::<f32>()
                    })
                })
                .sum::<f32>()
        };
        let old = error(&original.pixels);
        let new = error(&improved.pixels);
        assert!(new < old, "{layout:?}: {new} vs {old}");
        let unchanged = recovered
            .patch(&[Edit::Set {
                node_id: "recover".into(),
                params: BTreeMap::from([("strength".into(), json!(0.0))]),
            }])
            .unwrap();
        assert_eq!(
            original.pixels,
            render(&image, &unchanged, "zero", &working(), resources)
                .unwrap()
                .pixels
        );
    }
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
fn frequency_heal_transfers_mottled_color_or_fine_defects_independently() {
    let (width, height) = (128_u32, 64_u32);
    let source: Vec<_> = (0..height)
        .flat_map(|y| {
            (0..width).map(move |x| {
                let pattern = if (x + y) % 2 == 0 { 1.0 } else { -1.0 };
                let weave = 0.02 * pattern;
                if x < width / 2 {
                    return [0.38 + weave, 0.35 + weave, 0.32 + weave, 1.0];
                }
                let fold = 0.005 * (y as f32 - 32.0);
                let mottling = 0.14 * (-((x as f32 - 96.0) / 13.0).powi(2)).exp();
                let defect = if x.abs_diff(96) <= 4 && y.abs_diff(32) <= 4 {
                    0.08 * pattern
                } else {
                    0.0
                };
                let fine = weave + defect;
                [
                    0.38 + fold + fine + mottling,
                    0.35 + fold + fine,
                    0.32 + fold + fine,
                    1.0,
                ]
            })
        })
        .collect();
    let image = raster(width, height, 1, source.clone());
    let base = baseline(&image);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let heal = |band, sigma| {
        let mut edit = insert(
            "repair",
            "heal",
            json!({
                "frame": "source", "source": [32.5, 32.5], "target": [96.5, 32.5],
                "radius": 15, "feather": 4, "sample_revision": "upstream", "band": band, "sigma": sigma
            }),
            None,
        );
        if let Edit::Insert { node, .. } = &mut edit {
            node.version = 2;
        }
        let recipe = base.patch(&[edit]).unwrap();
        let result = render(&image, &recipe, band, &working(), resources).unwrap();
        let region = Rect {
            x: 90,
            y: 28,
            width: 14,
            height: 9,
        };
        let regional = render(
            &image,
            &recipe,
            band,
            &RenderSpec {
                region: Some(region),
                ..working()
            },
            resources,
        )
        .unwrap();
        for y in 0..region.height {
            let start = (y * region.width) as usize;
            let full = ((y + region.y) * width + region.x) as usize;
            assert_eq!(
                regional.pixels[start..start + region.width as usize],
                result.pixels[full..full + region.width as usize]
            );
        }
        result.pixels
    };
    let low = heal("low", 3.0);
    let high = heal("high", 3.0);
    let broad_kernel = heal("high", 8.0);
    let center = (32 * width + 96) as usize;
    let chroma = |pixels: &[[f32; 4]]| pixels[center][0] - pixels[center][1];
    let texture = |pixels: &[[f32; 4]]| pixels[center][1] - pixels[center + 1][1];
    assert!((chroma(&low) - 0.03).abs() < 0.01);
    assert!((texture(&low) - texture(&source)).abs() < 0.002);
    assert!((texture(&high) - 0.04).abs() < 0.002);
    assert!((chroma(&high) - chroma(&source)).abs() < 0.01);
    assert!(chroma(&broad_kernel) < chroma(&high) - 0.015);
    let fold = |pixels: &[[f32; 4]]| {
        let lower = center + (6 * width) as usize;
        let upper = center - (6 * width) as usize;
        pixels[lower][1] - pixels[upper][1]
    };
    assert!((fold(&high) - fold(&source)).abs() < 0.002);
    assert_eq!(low[center - 16], source[center - 16]);
    assert_eq!(high[center - 16], source[center - 16]);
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
fn remove_assigns_donors_along_one_target_before_geometry() {
    let (width, height) = (32, 44);
    let colors = [0.18, 0.38, 0.66, 0.82];
    let band = |y| match y {
        0..12 => 0,
        12..23 => 1,
        23..32 => 2,
        _ => 3,
    };
    let is_target = |x, y| (12..18).contains(&x) && (4..40).contains(&y);
    let sleeve = [0.12, 0.09, 0.17, 1.0];
    let mut original = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let color = colors[band(y)];
            original.push(if (x, y) == (15, 31) || (x, y) == (2, 26) {
                sleeve
            } else if is_target(x, y) {
                [0.94, 0.04, 0.14, 0.5]
            } else {
                [color, color, color, 1.0]
            });
        }
    }
    let image = raster(width, height, 1, original.clone());
    let base = baseline(&image);
    let rasters = BTreeMap::new();
    let recipes = BTreeMap::new();
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &rasters,
        recipes: &recipes,
    };
    let frame = render(&image, &base, "base", &working(), resources)
        .unwrap()
        .frame;
    let mut masks = BTreeMap::new();
    let mut rectangle = |x, y, width, height| {
        let mask = create_mask(
            &frame,
            MaskKind::Rectangle {
                x,
                y,
                width,
                height,
                feather: 0.0,
            },
        )
        .unwrap();
        let id = mask.id.clone();
        masks.insert(id.clone(), mask);
        id
    };
    let target = rectangle(12.0, 4.0, 6.0, 36.0);
    let top = rectangle(10.0, 4.0, 10.0, 8.0);
    let middle = rectangle(10.0, 10.0, 10.0, 13.0);
    let snow = rectangle(10.0, 23.0, 10.0, 9.0);
    let sky_donors = rectangle(1.0, 1.0, 10.0, 10.0);
    let ridge_donors = rectangle(1.0, 12.0, 10.0, 11.0);
    let snow_donors = rectangle(1.0, 26.0, 2.0, 1.0);
    let deck_donors = rectangle(1.0, 32.0, 10.0, 10.0);
    let sleeve_target = rectangle(15.0, 31.0, 1.0, 1.0);
    let sleeve_donor = rectangle(2.0, 26.0, 1.0, 1.0);
    let protection = create_mask(
        &frame,
        MaskKind::Combine {
            operation: MaskOperation::Union,
            left: sleeve_target,
            right: sleeve_donor,
        },
    )
    .unwrap();
    let protection_id = protection.id.clone();
    masks.insert(protection_id.clone(), protection);
    let regions = json!([
        {"target_mask": top, "sampling_mask": sky_donors},
        {"target_mask": middle, "sampling_mask": ridge_donors},
        {"target_mask": snow, "sampling_mask": snow_donors}
    ]);
    let edit = serde_json::from_value(json!({
        "action": "insert",
        "node": {"id": "pole", "type": "remove", "version": 2, "mask": target,
            "params": {
                "donor_regions": regions, "sampling_mask": deck_donors,
                "protection_mask": protection_id, "guides": [[[1.5, 12.0], [29.5, 12.0]]],
                "grain": 0.0
            }
        }
    }))
    .unwrap();
    let recipe = base.patch(&[edit]).unwrap();
    let resources = MaskResources {
        masks: &masks,
        ..resources
    };
    let result = render(&image, &recipe, "painted", &working(), resources).unwrap();
    for (index, (&actual, &original)) in result.pixels.iter().zip(&original).enumerate() {
        let (x, y) = (index as u32 % width, index as u32 / width);
        let expected = if is_target(x, y) && (x, y) != (15, 31) {
            let color = colors[band(y)];
            [color, color, color, original[3]]
        } else {
            original
        };
        assert_eq!(actual, expected, "pixel ({x}, {y})");
    }

    let mut reversed = regions.as_array().unwrap().clone();
    reversed.swap(0, 1);
    let set_regions = |regions| quanta_core::Edit::Set {
        node_id: "pole".into(),
        params: [("donor_regions".into(), Value::Array(regions))].into(),
    };
    let reordered = recipe.patch(&[set_regions(reversed)]).unwrap();
    let action_key = |recipe| {
        quanta_render::compile(recipe, "pole", &working(), resources)
            .unwrap()
            .action_key()
            .to_owned()
    };
    assert_ne!(action_key(&recipe), action_key(&reordered));
    let reordered = render(&image, &reordered, "reordered", &working(), resources).unwrap();
    assert_eq!(reordered.pixels[(10 * width + 12) as usize][0], colors[1]);

    let region = Rect {
        x: 10,
        y: 28,
        width: 10,
        height: 8,
    };
    let crop = render(
        &image,
        &recipe,
        "painted",
        &RenderSpec {
            region: Some(region),
            ..working()
        },
        resources,
    )
    .unwrap();
    let expected = result
        .pixels
        .chunks_exact(width as usize)
        .skip(28)
        .take(8)
        .flat_map(|row| row[10..20].iter().copied())
        .collect::<Vec<_>>();
    assert_eq!(crop.pixels, expected);

    let mut no_donors = regions.as_array().unwrap().clone();
    no_donors[2]["sampling_mask"] = json!(target);
    let invalid = recipe.patch(&[set_regions(no_donors)]).unwrap();
    let error = render(&image, &invalid, "invalid", &working(), resources).unwrap_err();
    assert_eq!(error.code, "remove_no_donors");
    assert_eq!(
        error.field.as_deref(),
        Some("params.donor_regions[2].sampling_mask")
    );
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

#[test]
fn compiled_actions_share_computation_without_sharing_observation_provenance() {
    use quanta_render::{CheckpointCache, compile};

    let source = raster(9, 7, 1, vec![[0.25, 0.125, -0.0625, 1.0]; 63]);
    let base = baseline(&source);
    let prefix = base
        .patch(&[insert("lift", "exposure", json!({"ev": 0.5}), None)])
        .unwrap();
    let candidate = |id, ev| {
        prefix
            .patch(&[insert(id, "exposure", json!({"ev": ev}), None)])
            .unwrap()
    };
    let left = candidate("shadows", -0.25);
    let equivalent = candidate("renamed", -0.25);
    let right = candidate("highlights", 1.0);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let spec = RenderSpec {
        long_edge: Some(9),
        ..working()
    };
    let from_left = compile(&left, "left", &spec, resources).unwrap();
    let from_equivalent = compile(
        &equivalent,
        "different-parent",
        &RenderSpec {
            width: Some(9),
            height: Some(7),
            ..working()
        },
        resources,
    )
    .unwrap();
    let from_right = compile(&right, "right", &spec, resources).unwrap();
    assert_eq!(from_left.action_key(), from_equivalent.action_key());
    assert_ne!(from_left.frame().id, from_equivalent.frame().id);
    assert_ne!(from_left.action_key(), from_right.action_key());
    assert_ne!(
        from_left.action_key(),
        compile(&left, "left", &RenderSpec::default(), resources)
            .unwrap()
            .action_key()
    );
    let cache = CheckpointCache::new(4 * 9 * 7 * 16);
    let left_result = from_left.execute(&source, Some(&cache)).unwrap();
    let shared = from_equivalent.restore(left_result.pixels).unwrap();
    assert_eq!(shared.pixel_digest, left_result.pixel_digest);
    assert_eq!(shared.frame.revision, "different-parent");
    let before = cache.stats();
    let warm = from_right.execute(&source, Some(&cache)).unwrap();
    let cold = from_right.execute(&source, None).unwrap();
    assert_eq!(warm.pixel_digest, cold.pixel_digest);
    assert_ne!(warm.pixel_digest, shared.pixel_digest);
    assert_eq!(cache.stats().hits - before.hits, 1);
    cache.set_max_bytes(0);
    assert_eq!(cache.stats().resident_bytes, 0);
}

#[test]
fn retained_mask_dependencies_are_resolved_before_any_reusable_action() {
    use quanta_render::{CheckpointCache, compile};

    let source = raster(3, 2, 1, vec![[0.25, 0.25, 0.25, 1.0]; 6]);
    let base = baseline(&source);
    let empty = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let frame = render(&source, &base, "input", &working(), empty)
        .unwrap()
        .frame;
    let digest = quanta_core::sha256(&[255; 6]);
    let raster = create_mask(
        &frame,
        MaskKind::Raster {
            digest: digest.clone(),
            width: 3,
            height: 2,
        },
    )
    .unwrap();
    let upstream = base
        .patch(&[insert(
            "sample-lift",
            "exposure",
            json!({"ev": 1}),
            Some(raster.id.clone()),
        )])
        .unwrap();
    let low = create_mask(
        &frame,
        MaskKind::LuminanceRange {
            min: 0.45,
            max: 0.75,
            feather: 0.0,
            upstream_revision: "upstream".to_owned(),
        },
    )
    .unwrap();
    let revision = base
        .patch(&[insert(
            "lift",
            "exposure",
            json!({"ev": 2}),
            Some(low.id.clone()),
        )])
        .unwrap();
    let masks = [(raster.id.clone(), raster), (low.id.clone(), low)].into();
    let recipes = [("upstream".to_owned(), upstream)].into();
    let rasters = BTreeMap::from([(digest, vec![1.0_f32; 6])]);
    let resources = MaskResources {
        masks: &masks,
        rasters: &rasters,
        recipes: &recipes,
    };
    let checkpoints = CheckpointCache::new(2048);
    let compiled = compile(&revision, "masked", &working(), resources).unwrap();
    let coverage_node = compiled
        .graph()
        .nodes
        .values()
        .find(|node| node.inputs.iter().any(|input| input.role == "luminance"))
        .unwrap();
    assert_eq!(
        compiled.graph().nodes[&coverage_node.inputs[0].node].operation,
        "exposure"
    );
    compiled.execute(&source, Some(&checkpoints)).unwrap();
    let broken = MaskResources {
        rasters: &BTreeMap::new(),
        ..resources
    };
    assert_eq!(
        compile(&revision, "masked", &working(), broken)
            .err()
            .unwrap()
            .code,
        "invalid_mask_data"
    );
    let absent_upstream = MaskResources {
        recipes: &BTreeMap::new(),
        ..resources
    };
    assert_eq!(
        compile(&revision, "masked", &working(), absent_upstream)
            .err()
            .unwrap()
            .code,
        "frame_mismatch"
    );
}

#[test]
fn warped_output_regions_match_the_full_traversal_bit_for_bit() {
    use quanta_render::{OutputTraversal, compile, render_reference};

    let source = raster(
        11,
        9,
        6,
        (0..99)
            .map(|index| {
                let value = (index % 17) as f32 / 13.0;
                [
                    value - 0.0625,
                    value * 2.0,
                    value / 7.0,
                    (index % 6) as f32 / 5.0,
                ]
            })
            .collect(),
    );
    let base = baseline(&source);
    let warped = base
        .patch(&[insert(
            "level",
            "straighten",
            json!({"degrees": 17.5}),
            None,
        )])
        .unwrap();
    let sharpened = warped
        .patch(&[insert(
            "sharpen",
            "sharpen",
            json!({"amount": 0.7, "radius": 2}),
            None,
        )])
        .unwrap();
    let empty = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let frame = render(&source, &base, "input", &working(), empty)
        .unwrap()
        .frame;
    let mask = create_mask(
        &frame,
        MaskKind::Gradient {
            start: [0.0, 0.0],
            end: [9.0, 11.0],
        },
    )
    .unwrap();
    let mask_id = mask.id.clone();
    let masks = [(mask_id.clone(), mask)].into();
    let resources = MaskResources {
        masks: &masks,
        ..empty
    };
    for x in [0, 2, 12] {
        for y in [0, 3, 10] {
            let region = Rect {
                x,
                y,
                width: 3,
                height: 3,
            };
            for (recipe, overlay, coverage, traversal) in [
                (&warped, None, None, OutputTraversal::RequestedRegion),
                (
                    &warped,
                    Some(mask_id.clone()),
                    None,
                    OutputTraversal::RequestedRegion,
                ),
                (
                    &warped,
                    None,
                    Some(mask_id.clone()),
                    OutputTraversal::RequestedRegion,
                ),
                (
                    &sharpened,
                    Some(mask_id.clone()),
                    None,
                    if x == 12 && y == 10 {
                        OutputTraversal::FullGridSharpening
                    } else {
                        OutputTraversal::SharpenPrefix
                    },
                ),
            ] {
                let spec = RenderSpec {
                    width: Some(15),
                    height: Some(13),
                    region: Some(region),
                    overlay,
                    coverage,
                    ..RenderSpec::default()
                };
                let compiled = compile(recipe, "observation", &spec, resources).unwrap();
                let exact = compiled.execute(&source, None).unwrap();
                let reference =
                    render_reference(&source, recipe, "observation", &spec, resources).unwrap();
                assert_eq!(compiled.physical_plan().output_traversal, traversal);
                assert_eq!(exact.frame.id, reference.frame.id);
                assert_eq!(exact.settings, reference.settings);
                assert_eq!(exact.pixel_digest, reference.pixel_digest);
                assert_eq!(pack_pixels(&exact.pixels), pack_pixels(&reference.pixels));
            }
        }
    }
}

#[test]
fn compact_native_mask_samples_match_expanded_float_coverage() {
    use quanta_render::{RasterCoverage, RasterSource, compile};

    struct Compact(String, Vec<u8>);
    impl RasterSource for Compact {
        fn raster(&self, digest: &str) -> Option<RasterCoverage<'_>> {
            (digest == self.0).then_some(RasterCoverage::Bytes(&self.1))
        }
    }

    let source = raster(16, 16, 1, vec![[0.33, 0.11, 0.03, 0.5]; 256]);
    let base = baseline(&source);
    let empty = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let frame = render(&source, &base, "input", &working(), empty)
        .unwrap()
        .frame;
    let bytes = (0..=255).collect::<Vec<u8>>();
    let digest = quanta_core::sha256(&bytes);
    let expanded = BTreeMap::from([(
        digest.clone(),
        bytes.iter().map(|byte| f32::from(*byte) / 255.0).collect(),
    )]);
    let compact = Compact(digest.clone(), bytes);
    let mask = create_mask(
        &frame,
        MaskKind::Raster {
            digest,
            width: 16,
            height: 16,
        },
    )
    .unwrap();
    let id = mask.id.clone();
    let masks = BTreeMap::from([(id.clone(), mask)]);
    let with_floats = MaskResources {
        masks: &masks,
        rasters: &expanded,
        ..empty
    };
    let with_bytes = MaskResources {
        rasters: &compact,
        ..with_floats
    };
    let spec = RenderSpec {
        width: Some(29),
        height: Some(19),
        overlay: Some(id),
        ..RenderSpec::default()
    };
    let expanded = compile(&base, "overlay", &spec, with_floats).unwrap();
    let new = compile(&base, "overlay", &spec, with_bytes).unwrap();
    assert_eq!(expanded.action_key(), new.action_key());
    let reference = expanded.execute(&source, None).unwrap();
    let exact = new.execute(&source, None).unwrap();
    assert_eq!(reference.pixel_digest, exact.pixel_digest);
}

#[test]
fn identity_pointwise_regions_develop_only_the_required_source_pixels() {
    use quanta_render::{CheckpointCache, SourceTraversal, compile, render_reference};

    let mut source = raster(
        13,
        11,
        1,
        (0..143)
            .map(|index| {
                let value = (index % 17) as f32 / 16.0;
                [value, value / 2.0, value - 0.5, (index % 6) as f32 / 5.0]
            })
            .collect(),
    );
    source.info.interpretation.domain = InputDomain::DisplayReferred;
    source.info.interpretation.transfer = Transfer::Srgb;
    source.info.interpretation.bit_depth = 8;
    let base = baseline(&source);
    let recipe = base
        .patch(&[
            insert("lift", "exposure", json!({"ev": 1}), None),
            insert("contrast", "contrast", json!({"factor": 1.25}), None),
            insert(
                "mix",
                "rgb_matrix",
                json!({ "matrix": [[0.9, 0.1, 0.1], [0.0, 1.0, 0.0], [0.1, 0.1, 0.75]] }),
                None,
            ),
            insert("chroma", "saturation", json!({"factor": 0.65}), None),
        ])
        .unwrap();
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let cache = CheckpointCache::new(13 * 11 * 16 * 4);
    for x in [0, 3, 10] {
        for y in [0, 5, 8] {
            for profile in [
                OutputProfile::Working,
                OutputProfile::LinearSrgb,
                OutputProfile::Srgb,
            ] {
                let spec = RenderSpec {
                    region: Some(Rect {
                        x,
                        y,
                        width: 3,
                        height: 3,
                    }),
                    profile,
                    ..RenderSpec::default()
                };
                let compiled = compile(&recipe, "pointwise", &spec, resources).unwrap();
                assert_eq!(
                    compiled.physical_plan().source_traversal,
                    SourceTraversal::PointwiseRegionIfBounded
                );
                let actual = compiled.execute(&source, Some(&cache)).unwrap();
                let expected =
                    render_reference(&source, &recipe, "pointwise", &spec, resources).unwrap();
                assert_eq!(actual.frame.id, expected.frame.id);
                assert_eq!(actual.pixel_digest, expected.pixel_digest);
                assert_eq!(pack_pixels(&actual.pixels), pack_pixels(&expected.pixels));
            }
        }
    }
    assert_eq!(cache.stats().resident_bytes, 0);
    compile(&recipe, "full", &working(), resources)
        .unwrap()
        .execute(&source, Some(&cache))
        .unwrap();
    assert!(cache.stats().resident_bytes > 0);
    let region = RenderSpec {
        region: Some(Rect {
            x: 10,
            y: 8,
            width: 3,
            height: 3,
        }),
        ..working()
    };
    let before = cache.stats().hits;
    let compiled = compile(&recipe, "pointwise", &region, resources).unwrap();
    compiled.execute(&source, Some(&cache)).unwrap();
    assert_eq!(cache.stats().hits, before + 1);
}

#[test]
fn source_region_fallback_keeps_errors_outside_the_requested_pixels() {
    use quanta_render::{CheckpointCache, SourceTraversal, compile, render_reference};

    let mut source = raster(5, 5, 1, vec![[0.0, 0.0, 0.0, 1.0]; 25]);
    let base = baseline(&source);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let spec = RenderSpec {
        region: Some(Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        }),
        ..working()
    };
    let overflow = base
        .patch(&[insert(
            "overflow",
            "rgb_matrix",
            json!({"matrix": [[1e100, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]}),
            None,
        )])
        .unwrap();
    let neighborhood = base
        .patch(&[insert("blur", "denoise", json!({"amount": 0.4}), None)])
        .unwrap();
    assert_eq!(
        compile(&neighborhood, "neighborhood", &spec, resources)
            .unwrap()
            .physical_plan()
            .source_traversal,
        SourceTraversal::FullGrid
    );
    let compiled = compile(&overflow, "overflow", &spec, resources).unwrap();
    assert_eq!(
        compiled.physical_plan().source_traversal,
        SourceTraversal::FullGrid
    );
    if let DecodedPixels::Raster(pixels) = &mut source.pixels {
        pixels[24][0] = 0.5;
    }
    assert_eq!(
        compiled.execute(&source, None).unwrap_err().code,
        "render_error"
    );
    let region = compile(&base, "raster", &spec, resources).unwrap();
    assert_eq!(
        region.physical_plan().source_traversal,
        SourceTraversal::PointwiseRegionIfBounded
    );
    if let DecodedPixels::Raster(pixels) = &mut source.pixels {
        pixels[24][0] = 8.0;
    }
    let cache = CheckpointCache::new(2048);
    let actual = region.execute(&source, Some(&cache)).unwrap();
    assert!(cache.stats().resident_bytes > 0);
    assert_eq!(
        actual.pixel_digest,
        render_reference(&source, &base, "raster", &spec, resources)
            .unwrap()
            .pixel_digest
    );
    if let DecodedPixels::Raster(pixels) = &mut source.pixels {
        pixels[24][0] = f32::NAN;
    }
    assert_eq!(
        region.execute(&source, None).unwrap_err().code,
        "invalid_source"
    );
}

#[test]
fn sharpen_prefix_accumulates_neighborhoods_and_preserves_rolling_sums() {
    use quanta_render::{OutputTraversal, SourceTraversal, compile, render_reference};

    let source = raster(
        31,
        17,
        1,
        (0..527)
            .map(|i| {
                let v = ((i * 173 + 31) % 391) as f32 / 391.0;
                [v, v * 0.85, v - 0.03, (i % 7) as f32 / 6.0]
            })
            .collect(),
    );
    let base = baseline(&source);
    let recipe = base
        .patch(&[
            insert("lift", "exposure", json!({"ev": 0.6}), None),
            insert(
                "broad",
                "sharpen",
                json!({"amount": 0.4, "radius": 5}),
                None,
            ),
            insert("fine", "sharpen", json!({"amount": 0.9, "radius": 2}), None),
            insert(
                "inactive",
                "sharpen",
                json!({"amount": 0.0, "radius": 19}),
                None,
            ),
        ])
        .unwrap();
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    for x in [0, 1, 12, 29] {
        for y in [0, 3, 8, 15] {
            let spec = RenderSpec {
                region: Some(Rect {
                    x,
                    y,
                    width: 2,
                    height: 2,
                }),
                ..RenderSpec::default()
            };
            let compiled = compile(&recipe, "sharpened", &spec, resources).unwrap();
            let plan = compiled.physical_plan();
            assert_eq!(
                plan.output_work,
                Rect {
                    x: 0,
                    y: 0,
                    width: (x + 9).min(31),
                    height: (y + 9).min(17)
                }
            );
            let full = plan.output_work.width == 31 && plan.output_work.height == 17;
            assert_eq!(
                plan.output_traversal,
                if full {
                    OutputTraversal::FullGridSharpening
                } else {
                    OutputTraversal::SharpenPrefix
                }
            );
            assert_eq!(
                plan.source_traversal,
                if full {
                    SourceTraversal::FullGrid
                } else {
                    SourceTraversal::PointwiseRegionIfBounded
                }
            );
            let actual = compiled.execute(&source, None).unwrap();
            let expected =
                render_reference(&source, &recipe, "sharpened", &spec, resources).unwrap();
            assert_eq!(actual.pixel_digest, expected.pixel_digest);
            assert_eq!(pack_pixels(&actual.pixels), pack_pixels(&expected.pixels));
        }
    }
}

#[test]
fn sharpen_memory_bound_includes_window_scratch_and_complete_warp_steps() {
    use quanta_render::output_working_bytes;

    let source = raster(61, 173, 1, vec![[0.25, 0.5, 0.75, 1.0]; 61 * 173]);
    let base = baseline(&source);
    let spec = RenderSpec {
        region: Some(Rect {
            x: 10,
            y: 104,
            width: 6,
            height: 4,
        }),
        ..RenderSpec::default()
    };
    let sharpen = || insert("fine", "sharpen", json!({"amount": 0.9, "radius": 3}), None);
    let plan = base.patch(&[sharpen()]).unwrap().resolve_plan().unwrap();
    assert_eq!(
        output_working_bytes(&plan, &spec, false).unwrap(),
        19 * (111 * 16 + 8 * 32)
    );
    assert_eq!(
        output_working_bytes(&plan, &spec, true).unwrap(),
        61 * 173 * 48
    );
    let warped = base
        .patch(&[
            insert("level", "straighten", json!({"degrees": 17.5}), None),
            sharpen(),
        ])
        .unwrap()
        .resolve_plan()
        .unwrap();
    assert!(output_working_bytes(&warped, &spec, false).unwrap() >= 2 * 61 * 173 * 16);
}

#[test]
fn grain_is_pinned_to_source_and_integrated_on_reduced_delivery_grids() {
    let image = raster(80, 48, 1, vec![[0.32, 0.24, 0.14, 0.8]; 80 * 48]);
    let resources = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let base = baseline(&image);
    let make = |seed, size, strength| {
        base.patch(&[insert(
            "grain",
            "film_grain",
            json!({"seed":seed,"size":size,"strength":strength}),
            None,
        )])
        .unwrap()
    };
    let develop = |recipe: &Recipe, spec: &RenderSpec| {
        render(&image, recipe, "test", spec, resources)
            .unwrap()
            .pixels
    };
    let fine = make(u32::MAX, 1.0, 0.4);
    let full = develop(&fine, &working());
    assert_eq!(full, develop(&fine, &working()));
    assert_ne!(full, develop(&make(1, 1.0, 0.4), &working()));
    assert_eq!(
        develop(&base, &working()),
        develop(&make(1, 1.0, 0.0), &working())
    );
    let coarse = develop(&make(u32::MAX, 4.0, 0.4), &working());
    let variation = |pixels: &[[f32; 4]]| -> f64 {
        pixels
            .chunks_exact(80)
            .flat_map(|r| r.windows(2))
            .map(|p| f64::from((p[0][0] - p[1][0]).abs()))
            .sum()
    };
    assert!(variation(&coarse) < 0.6 * variation(&full));
    let cropped = fine
        .patch(&[insert(
            "crop",
            "crop",
            json!({"x":9,"y":7,"width":29,"height":17}),
            None,
        )])
        .unwrap();
    let cropped_pixels = develop(&cropped, &working());
    for (i, p) in cropped_pixels.iter().enumerate() {
        assert_eq!(*p, full[(7 + i / 29) * 80 + 9 + i % 29]);
        assert_eq!(p[3], 0.8);
        assert!((p[0] - p[1] - 0.08).abs() < 1e-6);
    }
    let reduced = develop(
        &fine,
        &RenderSpec {
            width: Some(10),
            height: Some(6),
            ..working()
        },
    );
    for (i, p) in reduced.iter().enumerate() {
        let (x, y) = (8 * (i % 10), 8 * (i / 10));
        let mean = (y..y + 8)
            .map(|j| {
                full[j * 80 + x..j * 80 + x + 8]
                    .iter()
                    .map(|c| f64::from(c[0]))
                    .sum::<f64>()
            })
            .sum::<f64>()
            / 64.0;
        assert!((f64::from(p[0]) - mean).abs() < 1e-7);
    }
}
