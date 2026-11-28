use std::collections::BTreeMap;

use quanta_core::{
    Alpha, CanvasGeometry, Edit, InputDomain, Interpretation, MaskKind, MaskOperation, Node,
    Recipe, Rect, SourceIdentity, Transfer,
};
use quanta_io::{DecodedImage, DecodedPixels, ImageInfo, RawLayout, RawPlane};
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
        "contrast",
        "saturation",
        "hue",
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
