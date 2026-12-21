use std::collections::BTreeMap;

use quanta_core::{
    Alpha, Edit, InputDomain, Interpretation, Mask, MaskKind, Node, Recipe, SourceIdentity,
    Transfer,
};
use quanta_io::{DecodedImage, DecodedPixels, ImageInfo};
use quanta_render::{MaskResources, OutputProfile, RenderSpec, Rendered, create_mask, render};
use serde_json::{Value, json};

fn raster(width: u32, height: u32, pixels: Vec<[f32; 4]>) -> DecodedImage {
    DecodedImage {
        info: ImageInfo {
            plane: 0,
            format: "optics-test".into(),
            interpretation: Interpretation {
                domain: InputDomain::SceneLinear,
                width,
                height,
                orientation: 1,
                bit_depth: 32,
                profile: "linear-srgb".into(),
                transfer: Transfer::Linear,
                alpha: Alpha::Straight,
                decoder: "test".into(),
            },
            interpretation_basis: "declared".into(),
            icc_digest: None,
            raw: None,
        },
        pixels: DecodedPixels::Raster(pixels),
    }
}

fn edit(kind: &str, version: u32, params: Value) -> Edit {
    Edit::Insert {
        node: Node {
            id: kind.into(),
            kind: kind.into(),
            version,
            params: serde_json::from_value(params).unwrap(),
            mask: None,
        },
        after: None,
    }
}

fn develop(image: &DecodedImage, edits: &[Edit]) -> Rendered {
    develop_masked(image, edits, &BTreeMap::new())
}

fn develop_masked(
    image: &DecodedImage,
    edits: &[Edit],
    masks: &BTreeMap<String, Mask>,
) -> Rendered {
    let recipe = Recipe::new(SourceIdentity {
        digest: "0".repeat(64),
        plane: 0,
        interpretation: image.info.interpretation.clone(),
    })
    .patch(edits)
    .unwrap();
    render(
        image,
        &recipe,
        "test",
        &RenderSpec {
            profile: OutputProfile::Working,
            ..RenderSpec::default()
        },
        MaskResources {
            masks,
            rasters: &BTreeMap::new(),
            recipes: &BTreeMap::new(),
        },
    )
    .unwrap()
}

fn color(luma: f32, red: f32, blue: f32, alpha: f32) -> [f32; 4] {
    let green = luma - 0.2126 * red - 0.0722 * blue;
    [green + red, green, green + blue, alpha]
}

fn luma([r, g, b, _]: [f32; 4]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[test]
fn manual_vignette_and_lateral_ca_are_radial_and_preserve_alpha() {
    let (width, height) = (12, 8);
    let pixels: Vec<_> = (0..width * height)
        .map(|i| {
            let value = (i % width) as f32 / width as f32;
            [value, value, value, 0.5]
        })
        .collect();
    let image = raster(width, height, pixels.clone());
    let falloff = develop(&image, &[edit("lens_vignette", 2, json!({"k1": -0.5}))]);
    let i = 10;
    let r2 = ((10.5_f32 - 6.0).powi(2) + (4.0_f32 - 0.5).powi(2)) / (36.0 + 16.0);
    let expected = pixels[i][0] / (1.0 - 0.5 * r2);
    assert!((falloff.pixels[i][0] - expected).abs() < 1e-6);
    assert_eq!(falloff.pixels[i][3], 0.5);

    let aligned = develop(
        &image,
        &[edit(
            "lens_chromatic_aberration",
            2,
            json!({
                "red_k0": 0.1,
                "blue_k0": -0.1
            }),
        )],
    );
    let px = aligned.pixels[i];
    assert!((px[0] - (10.0 + 0.45) / 12.0).abs() < 1e-6);
    assert!((px[2] - (10.0 - 0.45) / 12.0).abs() < 1e-6);
    assert_eq!(px[1], pixels[i][1]);
    assert_eq!(px[3], pixels[i][3]);
    assert!(aligned.settings.lens_calibrations.is_empty());
}

#[test]
fn a_v2_profile_matches_the_v1_canon_anchor_and_pins_the_new_asset() {
    let pixels = (0..96)
        .map(|i| [(i % 12) as f32 / 12.0, 0.5, (i / 12) as f32 / 8.0, 1.0])
        .collect();
    let image = raster(12, 8, pixels);
    let legacy = "canon-efs-17-55-17-f28-10m-v1";
    let profile = "canon-efs-17-55-v1";
    let legacy_edits = [
        "lens_vignette",
        "lens_chromatic_aberration",
        "lens_distortion",
    ]
    .map(|kind| edit(kind, 1, json!({"profile": legacy})));
    let calibrated_edits = [
        edit(
            "lens_vignette",
            2,
            json!({"profile": profile, "focal_length_mm": 17.0, "aperture": 2.8, "focus_distance_m": 10.0}),
        ),
        edit(
            "lens_chromatic_aberration",
            2,
            json!({"profile": profile, "focal_length_mm": 17.0}),
        ),
        edit(
            "lens_distortion",
            2,
            json!({"profile": profile, "focal_length_mm": 17.0}),
        ),
    ];
    let legacy = develop(&image, &legacy_edits);
    let calibrated = develop(&image, &calibrated_edits);
    for (old, new) in legacy
        .pixels
        .iter()
        .flatten()
        .zip(calibrated.pixels.iter().flatten())
    {
        assert!((old - new).abs() < 1e-6, "{old} differs from {new}");
    }
    assert_eq!(calibrated.settings.lens_calibrations.len(), 1);
    assert_ne!(
        legacy.settings.lens_calibrations,
        calibrated.settings.lens_calibrations
    );
}

#[test]
fn defringe_removes_local_purple_and_green_excursions_without_recoloring_objects() {
    let (width, height) = (22, 11);
    let pixels: Vec<_> = (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let alpha = if y == 0 { 0.0 } else { 0.8 };
            match x {
                0..6 => color(0.1, 0.0, 0.0, alpha),
                6 => {
                    let cast = if y < 5 { 0.31 } else { -0.25 };
                    color(0.41, cast, cast, alpha)
                }
                7..14 => color(0.85, 0.0, 0.0, alpha),
                _ => color(0.52, 0.31, 0.31, alpha),
            }
        })
        .collect();
    let image = raster(width, height, pixels);
    let base = develop(&image, &[]);
    let corrected = develop(&image, &[edit("defringe", 1, json!({}))]);
    let purple_only = develop(&image, &[edit("defringe", 1, json!({"color": "purple"}))]);
    let at = |x: u32, y: u32| (y * width + x) as usize;
    for y in [3, 7] {
        let i = at(6, y);
        assert!((corrected.pixels[i][0] - corrected.pixels[i][1]).abs() < 1e-6);
        assert!((luma(corrected.pixels[i]) - luma(base.pixels[i])).abs() < 1e-6);
        assert_eq!(corrected.pixels[i][3], base.pixels[i][3]);
    }
    assert_eq!(purple_only.pixels[at(6, 7)], base.pixels[at(6, 7)]);
    for (x, y) in [(6, 0), (14, 4), (15, 4), (18, 7), (7, 2)] {
        let i = at(x, y);
        assert_eq!(corrected.pixels[i], base.pixels[i]);
    }
}

#[test]
fn chroma_moire_reduces_color_oscillation_and_retains_weave_and_single_color_edges() {
    let (width, height) = (32, 12);
    let pixels: Vec<_> = (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let luma = if y % 2 == 0 { 0.45 } else { 0.60 };
            let chroma = match x {
                0..15 => {
                    if x % 2 == 0 {
                        0.20
                    } else {
                        -0.20
                    }
                }
                15..24 => 0.1,
                _ => 0.3,
            };
            color(luma, chroma, -0.02, 0.75)
        })
        .collect();
    let image = raster(width, height, pixels);
    let base = develop(&image, &[]);
    let corrected = develop(&image, &[edit("chroma_moire", 1, json!({}))]);
    for (a, b) in base.pixels.iter().zip(&corrected.pixels) {
        assert!((luma(*a) - luma(*b)).abs() < 1e-6);
        assert_eq!(a[3], b[3]);
    }
    let mask = create_mask(
        &base.frame,
        MaskKind::Rectangle {
            x: 3.0,
            y: 2.0,
            width: 8.0,
            height: 4.0,
            feather: 0.0,
        },
    )
    .unwrap();
    let mut localized = edit("chroma_moire", 1, json!({}));
    let Edit::Insert { node, .. } = &mut localized else {
        unreachable!()
    };
    node.mask = Some(mask.id.clone());
    let masks = BTreeMap::from([(mask.id.clone(), mask)]);
    let localized = develop_masked(&image, &[localized], &masks);
    for (index, pixel) in localized.pixels.iter().enumerate() {
        let x = index as u32 % width;
        let y = index as u32 / width;
        let expected = if (3..11).contains(&x) && (2..6).contains(&y) {
            corrected.pixels[index]
        } else {
            base.pixels[index]
        };
        assert_eq!(*pixel, expected, "({x}, {y})");
    }
    let rg = |x: u32, y: u32, render: &Rendered| {
        let [r, g, _, _] = render.pixels[(y * width + x) as usize];
        r - g
    };
    assert!(
        (rg(6, 6, &corrected) - rg(7, 6, &corrected)).abs()
            < (rg(6, 6, &base) - rg(7, 6, &base)).abs() * 0.2
    );
    for x in 20..28 {
        let i = (5 * width + x) as usize;
        assert_eq!(corrected.pixels[i], base.pixels[i]);
    }
}

#[test]
fn highlight_diffusion_spreads_light_without_blurring_or_tinting_the_source() {
    let mut pixels = vec![[0.08, 0.09, 0.10, 1.0]; 31 * 15];
    let center = 7 * 31 + 15;
    pixels[center] = [2.0, 1.6, 1.1, 1.0];
    pixels[center + 2] = [1.0, 0.5, 0.0, 0.0];
    let image = raster(31, 15, pixels);
    let base = develop(&image, &[]);
    let apply = |params| develop(&image, &[edit("highlight_diffusion", 1, params)]);
    let neutral = apply(json!({"sigma": 1.0, "strength": 1.0}));
    let warm = apply(json!({"sigma": 1.0, "strength": 1.0, "warmth": 0.7}));

    assert_eq!(neutral.pixels[center], base.pixels[center]);
    assert_eq!(warm.pixels[center], base.pixels[center]);
    assert_eq!(warm.pixels[center + 2], base.pixels[center + 2]);
    assert_eq!(warm.pixels[center + 4], base.pixels[center + 4]);
    let receiver = center - 1;
    let delta = |result: &Rendered, c: usize| result.pixels[receiver][c] - base.pixels[receiver][c];
    assert!(delta(&neutral, 0) > 0.0);
    assert!((delta(&neutral, 0) - delta(&neutral, 2)).abs() < 1e-6);
    assert!(delta(&warm, 0) > delta(&warm, 2));
    assert!((luma(neutral.pixels[receiver]) - luma(warm.pixels[receiver])).abs() < 1e-6);
    assert_eq!(
        neutral.pixels,
        apply(json!({"sigma": 1.0, "strength": 1.0})).pixels
    );
    assert_eq!(base.pixels, apply(json!({"sigma": 0.0})).pixels);
    assert_eq!(base.pixels, apply(json!({"strength": 0.0})).pixels);
}

#[test]
fn highlight_diffusion_only_uses_visible_sources_and_respects_the_receiving_mask() {
    let mut pixels = vec![[0.12, 0.12, 0.12, 1.0]; 11 * 9];
    let at = |x, y| (y * 11 + x) as usize;
    pixels[at(5, 4)] = [100.0, 100.0, 100.0, 0.0];
    let transparent = raster(11, 9, pixels.clone());
    let edit_op = || {
        edit(
            "highlight_diffusion",
            1,
            json!({"sigma": 1.0, "strength": 1.0}),
        )
    };
    assert_eq!(
        develop(&transparent, &[]).pixels,
        develop(&transparent, &[edit_op()]).pixels
    );
    for value in [0.2, 1.6] {
        let flat = raster(3, 2, vec![[value, value, value, 1.0]; 6]);
        assert_eq!(
            develop(&flat, &[]).pixels,
            develop(&flat, &[edit_op()]).pixels
        );
    }

    pixels[at(5, 4)] = [2.0, 2.0, 2.0, 1.0];
    let image = raster(11, 9, pixels);
    let base = develop(&image, &[]);
    let mask = create_mask(
        &base.frame,
        MaskKind::Rectangle {
            x: 6.0,
            y: 4.0,
            width: 1.0,
            height: 1.0,
            feather: 0.0,
        },
    )
    .unwrap();
    let Edit::Insert { mut node, after } = edit_op() else {
        unreachable!()
    };
    node.mask = Some(mask.id.clone());
    let result = develop_masked(
        &image,
        &[Edit::Insert { node, after }],
        &BTreeMap::from([(mask.id.clone(), mask)]),
    );
    assert!(result.pixels[at(6, 4)][0] > base.pixels[at(6, 4)][0]);
    for (i, pixel) in result.pixels.iter().enumerate() {
        if i != at(6, 4) {
            assert_eq!(pixel, &base.pixels[i]);
        }
    }
}
