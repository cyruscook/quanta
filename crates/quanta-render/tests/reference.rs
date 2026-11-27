use std::collections::BTreeMap;

use quanta_core::{
    Alpha, Edit, InputDomain, Interpretation, MaskKind, MaskOperation, Node, Recipe, Rect,
    SourceIdentity, Transfer,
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
