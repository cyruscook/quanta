use std::collections::BTreeMap;

use quanta_core::{RENDERER_VERSION, operation_schema, operation_schema_for_renderer};
use quanta_store::Manifest;
#[cfg(feature = "native")]
use quanta_store::Store;
use serde_json::{Value, json};

use crate::{
    Command, DiscoverRequest, DiscoverResult, Error, IntentRecipe, IntentStep, PhotographicIntent,
    Result,
};

#[cfg(feature = "native")]
impl crate::Service {
    pub fn discover(&self, request: DiscoverRequest) -> Result<DiscoverResult> {
        let manifest = request
            .document
            .as_ref()
            .map(|document| Store::open(document)?.read())
            .transpose()?;
        discover(manifest.as_ref(), request)
    }
}

pub fn discover(manifest: Option<&Manifest>, request: DiscoverRequest) -> Result<DiscoverResult> {
    let mut recipes = intent_recipes()
        .into_iter()
        .filter(|recipe| request.intent.is_none_or(|intent| intent == recipe.intent))
        .collect::<Vec<_>>();
    let (renderer_version, revision) = if let Some(manifest) = manifest {
        let revision = manifest.revision(request.revision.as_deref().unwrap_or(&manifest.head))?;
        recipes.retain(|recipe| {
            (recipe.intent != PhotographicIntent::MakeSilhouette
                || revision.recipe.renderer_version == RENDERER_VERSION)
                && (recipe.intent != PhotographicIntent::RollOffHighlights
                    || !revision
                        .recipe
                        .operations
                        .iter()
                        .any(|node| node.kind == "filmic_rgb"))
                && operation_schema_for_renderer(
                    &recipe.operation.kind,
                    recipe.operation.version,
                    &revision.recipe.renderer_version,
                )
                .is_ok()
                && recipe
                    .operation
                    .domains
                    .contains(&revision.recipe.source.interpretation.domain)
        });
        (
            revision.recipe.renderer_version.clone(),
            Some(revision.id.clone()),
        )
    } else if request.revision.is_some() {
        return Err(
            Error::new("invalid_request", "A revision requires a document").field("revision"),
        );
    } else {
        (RENDERER_VERSION.to_owned(), None)
    };

    Ok(DiscoverResult {
        renderer_version,
        revision,
        recipes,
    })
}

pub(crate) fn intent_recipes() -> Vec<IntentRecipe> {
    vec![
        warm_highlights(),
        quiet_greens(),
        make_silhouette(),
        remove_distraction(),
        roll_off_highlights(),
        pale_sky_deeper_foliage(),
        correct_local_color_cast(),
        dodge_and_burn(),
        reduce_atmospheric_haze(),
        refine_detail(),
        reduce_optical_artifact(PhotographicIntent::ReduceColorFringes),
        reduce_optical_artifact(PhotographicIntent::ReduceFabricMoire),
        repair_fine_defects(),
        even_blemish_tone(),
        adaptive_photographic_grade(),
        extract_subject(),
        match_film_grain(),
        match_delivery_color(),
    ]
}

fn match_delivery_color() -> IntentRecipe {
    let mut inputs = inputs();
    inputs.extend([
        ("review_region", "Output rectangle over representative skin or saturated fabric. Use the same rectangle for all three views."),
        ("subject_mask", "Retained fractional mask protecting everything outside the target color area."),
        ("hue_degrees", "OKLCh hue angle of the target color in working RGB. Measure a representative patch before editing."),
        ("chroma_factor", "Use 1 if the views already agree, or start at 0.9 to lower chroma before the narrower destination mapping."),
    ]);
    let render_views = |revision| {
        [
            ("srgb", None),
            ("display_p3", None),
            ("srgb", Some("fogra39_coated")),
        ]
        .map(|(profile, proof)| {
            step(
                Command::Render,
                json!({
                    "document": "$document", "revision": revision, "profile": profile,
                    "gamut_mapping": "luminance_preserving", "proof": proof,
                    "region": "$review_region", "targets": ["preview"],
                }),
                [],
            )
        })
    };
    let mut steps = Vec::from(render_views("$base_revision"));
    steps.push(step(Command::Apply, json!({
        "document": "$document", "base_revision": "$base_revision", "edits": [{
            "action": "insert", "node": {"id": "delivery_color", "type": "hue_grade", "version": 2,
                "mask": "$subject_mask", "params": {"center_degrees": "$hue_degrees",
                "width_degrees": 70, "chroma_factor": "$chroma_factor"}}
        }],
    }), [("delivery_revision", "/revision/id")]));
    steps.extend(render_views("$delivery_revision"));
    IntentRecipe {
        intent: PhotographicIntent::MatchDeliveryColor,
        title: "Match color across photographic deliveries",
        description: "View the same skin or fabric patch in tagged sRGB and Display P3 with luminance-preserving gamut mapping. Use the coated offset proof to check shade separation and folds in saturated fabrics. Where a narrow gamut changes the target color, lower chroma gently in a masked hue band and compare the three views again. Check that skin undertones and neighboring colors stay consistent. Export the selected revision in the requested profile with the same gamut mapping.",
        operation: operation_schema("hue_grade", 2).expect("registered hue grading operation"),
        mask_type: None,
        inputs,
        steps,
        half_strength: Vec::new(),
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn match_film_grain() -> IntentRecipe {
    let mut inputs = inputs();
    inputs.extend([
        (
            "intact_region",
            "Native canvas rectangle over a smooth intact area of similar tone",
        ),
        (
            "repair_region",
            "Native canvas rectangle spanning the repair and an intact edge",
        ),
        (
            "target_mask",
            "Retained fractional mask of the area to receive grain",
        ),
        (
            "delivery_edge",
            "Long edge of the intended delivery in pixels",
        ),
    ]);
    IntentRecipe {
        intent: PhotographicIntent::MatchFilmGrain,
        title: "Match the grain of a scanned photograph",
        description: "Sample an intact area of similar tone. Inspect its grain spacing and tonal spread at native scale. Add grain through the repair mask, adjust size in source pixels and strength until the texture joins cleanly, then compare at the intended delivery size. Keep the seed fixed while tuning.",
        operation: operation_schema("film_grain", 1).expect("registered film grain"),
        mask_type: None,
        inputs,
        steps: vec![
            step(
                Command::Render,
                json!({"document":"$document", "revision":"$base_revision",
                "region":"$intact_region", "targets":["preview"]}),
                [],
            ),
            step(
                Command::Measure,
                json!({"document":"$document", "revision":"$base_revision",
                "measurement":{"region":"$intact_region", "stage":"working","percentiles":[0.16,0.5,0.84]}}),
                [],
            ),
            step(
                Command::Apply,
                json!({"document":"$document", "base_revision":"$base_revision",
                "edits":[{"action":"insert","node":{"id":"scan_grain","type":"film_grain","version":1,
                    "mask":"$target_mask","params":{"seed":17,"strength":0.25,"size":1.5}}}]}),
                [("grain_revision", "/revision/id")],
            ),
            step(
                Command::Compare,
                json!({"document":"$document","revision":"$base_revision",
                "other_revision":"$grain_revision","region":"$repair_region","mode":"aligned"}),
                [],
            ),
            step(
                Command::Compare,
                json!({"document":"$document","revision":"$base_revision",
                "other_revision":"$grain_revision","long_edge":"$delivery_edge","mode":"aligned"}),
                [],
            ),
        ],
        half_strength: Vec::new(),
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn extract_subject() -> IntentRecipe {
    let mut inputs = inputs();
    inputs.extend([
        (
            "target_mask",
            "Retained mask ID for the subject. Use refine mask geometry with a positive edge_radius to trace fractional coverage around hair and soft edges.",
        ),
        (
            "edge_region",
            "Native output rectangle containing the subject edge and adjoining background.",
        ),
        (
            "intended_background",
            "Intended solid review backdrop as three sRGB byte values [red, green, blue].",
        ),
    ]);
    let backdrop = |background| {
        step(
            Command::Render,
            json!({
                "document": "$document", "revision": "$cutout_revision",
                "region": "$edge_region", "background": background, "targets": ["preview"]
            }),
            [],
        )
    };
    IntentRecipe {
        intent: PhotographicIntent::ExtractSubject,
        title: "Extract a subject with transparent edges",
        description: "Inspect fractional coverage before turning the retained selection into alpha. Review fine hair, translucent material and low-contrast boundaries over white, black and the intended background. Adjust decontaminate if the original background leaves a colored or bright fringe, and refine the mask if coverage is missing. Export the chosen revision as a straight-alpha PNG or TIFF.",
        operation: operation_schema("mask_to_alpha", 1)
            .expect("registered mask to alpha operation"),
        mask_type: None,
        inputs,
        steps: vec![
            step(
                Command::Render,
                json!({
                    "document": "$document", "revision": "$base_revision",
                    "region": "$edge_region", "coverage": "$target_mask", "targets": ["preview"]
                }),
                [],
            ),
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$base_revision",
                    "edits": [{"action": "insert", "node": {
                        "id": "subject_alpha", "type": "mask_to_alpha", "version": 1,
                        "mask": "$target_mask", "params": {"decontaminate": 0.75}
                    }}]
                }),
                [("cutout_revision", "/revision/id")],
            ),
            backdrop(json!([255, 255, 255])),
            backdrop(json!([0, 0, 0])),
            backdrop(json!("$intended_background")),
        ],
        half_strength: Vec::new(),
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn reduce_optical_artifact(intent: PhotographicIntent) -> IntentRecipe {
    let (operation, title, description) = if intent == PhotographicIntent::ReduceColorFringes {
        (
            "defringe",
            "Reduce purple or green fringes",
            "Trace the area with narrow colored fringes at bright edges. Correct lateral chromatic aberration first if red or blue channels are misaligned. Compare at native resolution and inspect nearby purple and green objects. Adjust color or radius to match the fringe.",
        )
    } else {
        (
            "chroma_moire",
            "Reduce fabric moiré",
            "Trace the fabric patch with repeated false color. Compare at native resolution and inspect both the pattern and nearby seams. Tune radius to cover the chroma oscillation and check that the weave and original color remain visible.",
        )
    };
    let mut inputs = inputs();
    inputs.extend([
        (
            "artifact_geometry",
            "Spatial mask geometry traced in the base preview at long edge 800",
        ),
        (
            "review_region",
            "Rectangle covering the artifact and nearby genuine color on the native output grid",
        ),
    ]);
    let compare_artifact = |candidate| {
        step(
            Command::Compare,
            json!({
                "document": "$document", "revision": "$base_revision",
                "other_revision": candidate, "mode": "aligned", "region": "$review_region"
            }),
            [],
        )
    };
    IntentRecipe {
        intent,
        title,
        description,
        operation: operation_schema(operation, 1).expect("registered optics operation"),
        mask_type: Some("polygon"),
        inputs,
        steps: vec![
            step(
                Command::Render,
                json!({"document": "$document", "revision": "$base_revision", "long_edge": 800}),
                [("frame", "/frame/id")],
            ),
            step(
                Command::Mask,
                json!({"document": "$document", "frame": "$frame", "geometry": "$artifact_geometry"}),
                [("artifact_mask", "/mask/id")],
            ),
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$base_revision", "edits": [{
                        "action": "insert", "node": {
                            "id": "color_artifact", "type": operation, "version": 1, "mask": "$artifact_mask"
                        }
                    }]
                }),
                [("corrected_revision", "/revision/id")],
            ),
            compare_artifact("$corrected_revision"),
        ],
        half_strength: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$corrected_revision", "edits": [{
                        "action": "set", "node_id": "color_artifact", "params": {"strength": 0.5}
                    }]
                }),
                [("half_revision", "/revision/id")],
            ),
            compare_artifact("$half_revision"),
        ],
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn adaptive_photographic_grade() -> IntentRecipe {
    IntentRecipe {
        intent: PhotographicIntent::AdaptivePhotographicGrade,
        title: "Try a grade fitted to the photograph",
        description: "Use the adaptive grade pack on a developed display-referred photograph. Review skin tones, neutrals, saturated colors and clipped highlights at both strengths. Assign a retained subject mask to the grade node when the background needs to keep its original color.",
        operation: operation_schema("adaptive_grade", 1)
            .expect("registered adaptive grade operation"),
        mask_type: None,
        inputs: inputs(),
        steps: vec![
            step(
                Command::Grade,
                json!({
                    "document": "$document", "revision": "$base_revision",
                    "id": "adaptive_photo_grade", "strength": crate::grade::DEFAULT_STRENGTH,
                }),
                [("graded_revision", "/revision/id")],
            ),
            compare("$base_revision", "$graded_revision"),
        ],
        half_strength: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$graded_revision",
                    "edits": [{
                        "action": "set", "node_id": "adaptive_photo_grade",
                        "params": {"strength": crate::grade::DEFAULT_STRENGTH / 2.0}
                    }]
                }),
                [("half_revision", "/revision/id")],
            ),
            compare("$base_revision", "$half_revision"),
        ],
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn pale_sky_deeper_foliage() -> IntentRecipe {
    IntentRecipe {
        intent: PhotographicIntent::PaleSkyDeeperFoliage,
        title: "Make the sky paler and foliage deeper",
        description: "Lift OKLab lightness and reduce chroma in the blue sky. Lower lightness in the foliage with a separate hue range. Tune both center angles to the photograph, inspect color transitions in the aligned comparison, and use wider feathers or spatial masks when needed.",
        operation: operation_schema("hue_grade", 2).expect("registered hue grade operation"),
        mask_type: None,
        inputs: inputs(),
        steps: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$base_revision", "edits": [{
                        "action": "insert", "node": {
                            "id": "pale_sky", "type": "hue_grade", "version": 2,
                            "params": {"center_degrees": 250.0, "width_degrees": 130.0,
                                "feather_fraction": 0.75, "lightness_delta": 0.06, "chroma_factor": 0.8}
                        }
                    }, {
                        "action": "insert", "node": {
                            "id": "deeper_foliage", "type": "hue_grade", "version": 2,
                            "params": {"center_degrees": 135.0, "width_degrees": 130.0,
                                "feather_fraction": 0.75, "lightness_delta": -0.05}
                        }
                    }]
                }),
                [("graded_revision", "/revision/id")],
            ),
            compare("$base_revision", "$graded_revision"),
        ],
        half_strength: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$graded_revision", "edits": [{
                        "action": "set", "node_id": "pale_sky",
                        "params": {"lightness_delta": 0.03, "chroma_factor": 0.9}
                    }, {
                        "action": "set", "node_id": "deeper_foliage",
                        "params": {"lightness_delta": -0.025}
                    }]
                }),
                [("half_revision", "/revision/id")],
            ),
            compare("$base_revision", "$half_revision"),
        ],
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn correct_local_color_cast() -> IntentRecipe {
    let mut inputs = inputs();
    inputs.extend([
        (
            "correction_geometry",
            "Mask geometry for the affected light, traced in the base preview at long edge 800. Feather where the lighting changes.",
        ),
        (
            "neutral_region",
            "Small rectangle on the base preview covering an expected neutral surface under the affected light. Pick an unclipped patch inside the mask's full-coverage interior.",
        ),
    ]);
    IntentRecipe {
        intent: PhotographicIntent::CorrectLocalColorCast,
        title: "Correct a local color cast",
        description: "Use an expected neutral patch under the affected light to propose a masked RGB correction. Compare the patch's working RGB before and after, then check the mask boundary and colors under other lighting in the aligned comparison. Save only after reviewing the result.",
        operation: operation_schema("rgb_matrix", 1).expect("registered RGB matrix operation"),
        mask_type: Some("polygon"),
        inputs,
        steps: vec![
            step(
                Command::Render,
                json!({"document": "$document", "revision": "$base_revision", "long_edge": 800}),
                [("frame", "/frame/id")],
            ),
            step(
                Command::Mask,
                json!({"document": "$document", "frame": "$frame", "geometry": "$correction_geometry"}),
                [("correction_mask", "/mask/id")],
            ),
            step(
                Command::Render,
                json!({"document": "$document", "revision": "$base_revision", "long_edge": 800, "overlay": "$correction_mask"}),
                [],
            ),
            step(
                Command::NeutralPatch,
                json!({"document": "$document", "revision": "$base_revision", "frame": "$frame",
                    "region": "$neutral_region", "mask": "$correction_mask"}),
                [
                    ("cast_edit", "/edit"),
                    ("patch_before", "/before"),
                    ("patch_after", "/after"),
                ],
            ),
            step(
                Command::Apply,
                json!({"document": "$document", "base_revision": "$base_revision", "edits": ["$cast_edit"]}),
                [("corrected_revision", "/revision/id")],
            ),
            compare("$base_revision", "$corrected_revision"),
        ],
        half_strength: Vec::new(),
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn roll_off_highlights() -> IntentRecipe {
    IntentRecipe {
        intent: PhotographicIntent::RollOffHighlights,
        title: "Roll off bright highlights",
        description: "Map RAW or scene-linear highlights into SDR with Filmic RGB. Set exposure for the midtones first. In the comparison, check highlight texture and saturated lights, and raise white_ev if bright detail still reaches pure white. Lower black_ev if shadows lose detail.",
        operation: operation_schema("filmic_rgb", 1).expect("registered Filmic RGB operation"),
        mask_type: None,
        inputs: inputs(),
        steps: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$base_revision", "edits": [{
                        "action": "insert", "node": { "id": "filmic_view", "type": "filmic_rgb", "version": 1 }
                    }]
                }),
                [("filmic_revision", "/revision/id")],
            ),
            compare("$base_revision", "$filmic_revision"),
        ],
        half_strength: Vec::new(),
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn reduce_atmospheric_haze() -> IntentRecipe {
    let mut inputs = inputs();
    inputs.insert(
        "edge_region",
        "Native output rectangle containing a skyline or similar strong boundary, with nearby dark and distant hazy areas when possible.",
    );
    IntentRecipe {
        intent: PhotographicIntent::ReduceAtmosphericHaze,
        title: "Reduce atmospheric haze",
        description: "Restore contrast to distant detail while retaining foreground shadows and gradual depth transitions. Inspect the estimated linear RGB atmospheric light and override it with a sampled haze color if the estimate follows a foreground highlight. Use a feathered mask to confine the correction to distant areas when needed. At native resolution, compare the skyline for halos and the shadows for color casts.",
        operation: operation_schema("dehaze", 1).expect("registered dehaze operation"),
        mask_type: None,
        inputs,
        steps: vec![
            step(
                Command::Apply,
                json!({"document": "$document", "base_revision": "$base_revision", "edits": [{
                    "action": "insert", "node": {"id": "haze_reduction", "type": "dehaze", "version": 1, "params": {"amount": 0.55}}
                }]}),
                [("dehazed_revision", "/revision/id")],
            ),
            step(
                Command::Explain,
                json!({"document": "$document", "revision": "$dehazed_revision", "dehaze_node": "haze_reduction", "region": "$edge_region"}),
                [("atmospheric_light", "/dehaze/atmospheric_light")],
            ),
            compare("$base_revision", "$dehazed_revision"),
            step(
                Command::Compare,
                json!({"document": "$document", "revision": "$base_revision", "other_revision": "$dehazed_revision", "mode": "aligned", "region": "$edge_region"}),
                [],
            ),
        ],
        half_strength: vec![step(
            Command::Apply,
            json!({"document": "$document", "base_revision": "$dehazed_revision", "edits": [{
                "action": "set", "node_id": "haze_reduction", "params": {"amount": 0.275}
            }]}),
            [("lighter_revision", "/revision/id")],
        )],
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn dodge_and_burn() -> IntentRecipe {
    let mut inputs = inputs();
    inputs.extend([
        (
            "target_geometry",
            "Feathered polygon traced in the base preview (long edge 800) around the area to dodge or burn",
        ),
        (
            "edge_region",
            "Rectangle on the native output grid including the selected area, visible texture and an adjacent bright or dark boundary",
        ),
    ]);
    IntentRecipe {
        intent: PhotographicIntent::DodgeAndBurn,
        title: "Dodge or burn a tonal region",
        description: "Lift a shadowed area by half a stop with a masked tone equalizer. Set center_ev and width_ev to match the local scene luminance, and use a negative ev to burn. Inspect the aligned comparison at native resolution for retained fine texture, a smooth transition and unchanged tones across strong edges.",
        operation: operation_schema("tone_equalizer", 1).expect("registered tone equalizer"),
        mask_type: Some("polygon"),
        inputs,
        steps: vec![
            step(
                Command::Render,
                json!({"document": "$document", "revision": "$base_revision", "long_edge": 800}),
                [("frame", "/frame/id")],
            ),
            step(
                Command::Mask,
                json!({"document": "$document", "frame": "$frame", "geometry": "$target_geometry"}),
                [("target_mask", "/mask/id")],
            ),
            step(
                Command::Render,
                json!({
                    "document": "$document", "revision": "$base_revision", "long_edge": 800,
                    "overlay": "$target_mask"
                }),
                [],
            ),
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$base_revision", "edits": [{
                        "action": "insert", "node": {
                            "id": "local_tone", "type": "tone_equalizer", "version": 1,
                            "params": {"ev": 0.5}, "mask": "$target_mask"
                        }
                    }]
                }),
                [("tone_revision", "/revision/id")],
            ),
            compare("$base_revision", "$tone_revision"),
            step(
                Command::Compare,
                json!({
                    "document": "$document", "revision": "$base_revision",
                    "other_revision": "$tone_revision", "mode": "aligned", "region": "$edge_region"
                }),
                [],
            ),
        ],
        half_strength: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$tone_revision", "edits": [{
                        "action": "set", "node_id": "local_tone", "params": {"ev": 0.25}
                    }]
                }),
                [("half_revision", "/revision/id")],
            ),
            compare("$tone_revision", "$half_revision"),
        ],
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn warm_highlights() -> IntentRecipe {
    IntentRecipe {
        intent: PhotographicIntent::WarmHighlights,
        title: "Warm the highlights",
        description: "Raise red and lower blue in bright areas with a linear RGB matrix and a feathered luminance mask from the base revision. Adjust the luminance range for the photograph and compare before saving.",
        operation: operation_schema("rgb_matrix", 1).expect("registered RGB matrix operation"),
        mask_type: Some("luminance_range"),
        inputs: inputs(),
        steps: vec![
            step(
                Command::Render,
                json!({"document": "$document", "revision": "$base_revision", "long_edge": 800}),
                [("frame", "/frame/id")],
            ),
            step(
                Command::Mask,
                json!({
                    "document": "$document", "frame": "$frame", "geometry": {
                        "type": "luminance_range", "min": 0.55, "max": 4.0,
                        "feather": 0.10, "upstream_revision": "$base_revision"
                    }
                }),
                [("mask", "/mask/id")],
            ),
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$base_revision", "edits": [{
                        "action": "insert", "node": {
                            "id": "highlight_warmth", "type": "rgb_matrix", "version": 1,
                            "params": {"gains": [1.06, 1.0, 0.94]}, "mask": "$mask"
                        }
                    }]
                }),
                [("warm_revision", "/revision/id")],
            ),
            compare("$base_revision", "$warm_revision"),
        ],
        half_strength: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$warm_revision", "edits": [{
                        "action": "set", "node_id": "highlight_warmth", "params": {
                            "matrix": [[1.03, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.97]]
                        }
                    }]
                }),
                [("half_revision", "/revision/id")],
            ),
            compare("$warm_revision", "$half_revision"),
        ],
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn quiet_greens() -> IntentRecipe {
    IntentRecipe {
        intent: PhotographicIntent::QuietGreens,
        title: "Quiet green foliage",
        description: "Reduce the chroma of yellow-green foliage using a feathered OKLCh hue range. Adjust the center and width to match the photograph, then compare before saving.",
        operation: operation_schema("hue_grade", 1).expect("registered hue grade operation"),
        mask_type: None,
        inputs: inputs(),
        steps: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$base_revision", "edits": [{
                        "action": "insert", "node": {
                            "id": "foliage_chroma", "type": "hue_grade", "version": 1,
                            "params": {"center_degrees": 135.0, "width_degrees": 80.0, "chroma_factor": 0.8}
                        }
                    }]
                }),
                [("quiet_revision", "/revision/id")],
            ),
            compare("$base_revision", "$quiet_revision"),
        ],
        half_strength: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$quiet_revision", "edits": [{
                        "action": "set", "node_id": "foliage_chroma", "params": {"chroma_factor": 0.9}
                    }]
                }),
                [("half_revision", "/revision/id")],
            ),
            compare("$quiet_revision", "$half_revision"),
        ],
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn make_silhouette() -> IntentRecipe {
    let mut inputs = inputs();
    inputs.extend([
        (
            "subject_geometry",
            "Mask geometry object traced in the base preview (long edge 800). Use a polygon for the subject outline and include any bright details that should become black.",
        ),
        (
            "edge_region",
            "Rectangle on the native output grid that crosses the silhouette boundary",
        ),
        (
            "interior_region",
            "Rectangle on the native output grid inside the intended silhouette, away from the feather and including any opening that should become black",
        ),
        (
            "protected_region",
            "Rectangle on the native output grid in the neighboring area to protect, clear of the intended feather",
        ),
    ]);

    let mut steps = vec![
        step(
            Command::Render,
            json!({"document": "$document", "revision": "$base_revision", "long_edge": 800}),
            [("frame", "/frame/id")],
        ),
        step(
            Command::Mask,
            json!({"document": "$document", "frame": "$frame", "geometry": "$subject_geometry"}),
            [("subject_mask", "/mask/id")],
        ),
        step(
            Command::Render,
            json!({
                "document": "$document", "revision": "$base_revision", "long_edge": 800,
                "overlay": "$subject_mask"
            }),
            [],
        ),
        step(
            Command::Render,
            json!({
                "document": "$document", "revision": "$base_revision", "region": "$edge_region",
                "coverage": "$subject_mask"
            }),
            [],
        ),
        silhouette_measure("$base_revision", "$protected_region", "protected_before"),
        silhouette_apply(
            "solid_silhouette",
            "rgb_matrix",
            json!({"gains": [0.0, 0.0, 0.0]}),
            "silhouette_revision",
        ),
    ];
    steps.extend(silhouette_review(
        "$silhouette_revision",
        "silhouette_interior",
        "protected_after",
    ));

    let mut texture_preserving = vec![silhouette_apply(
        "textured_silhouette",
        "luminance_curve",
        json!({"points": [[0.0, 0.0], [0.20, 0.0], [0.45, 0.12], [1.0, 1.0]]}),
        "textured_revision",
    )];
    texture_preserving.extend(silhouette_review(
        "$textured_revision",
        "textured_interior",
        "protected_textured",
    ));

    IntentRecipe {
        intent: PhotographicIntent::MakeSilhouette,
        title: "Make a silhouette",
        description: "Use a spatial mask and zero RGB gains for a solid black interior, including bright details inside the outline. Check coverage and feather at native resolution. Use the interior's exact- and near-black fractions and compare the protected region with its baseline. To retain ridge texture, reuse the subject mask and branch from the base with the flat-toe luminance curve in texture_preserving. Tune its toe to keep brighter ridge detail visible.",
        operation: operation_schema("rgb_matrix", 1).expect("registered RGB matrix operation"),
        mask_type: Some("polygon"),
        inputs,
        steps,
        half_strength: Vec::new(),
        texture_preserving,
        save: save_selected(),
    }
}

fn remove_distraction() -> IntentRecipe {
    let mut inputs = inputs();
    inputs.extend([
        (
            "target_geometry",
            "Polygon or other spatial mask geometry traced in the base preview (long edge 800). Cover the distraction and its fringes.",
        ),
        (
            "review_region",
            "Rectangle on the native output grid including the distraction and its surroundings",
        ),
    ]);
    IntentRecipe {
        intent: PhotographicIntent::RemoveDistraction,
        title: "Remove a distraction",
        description: "Fill a masked distraction from the surrounding photograph. Check the mask overlay before applying and inspect the repair at native resolution before saving. Use set_mask to replace the target mask. Use set to assign donor_regions along a continuous target, set the default sampling_mask, protect areas with protection_mask, supply guides as polylines with their observed frame, or adjust the amount of matched grain. Use remove on the node to discard the repair.",
        operation: operation_schema("remove", 2).expect("registered Remove operation"),
        mask_type: Some("polygon"),
        inputs,
        steps: vec![
            step(
                Command::Render,
                json!({"document": "$document", "revision": "$base_revision", "long_edge": 800}),
                [("frame", "/frame/id")],
            ),
            step(
                Command::Mask,
                json!({"document": "$document", "frame": "$frame", "geometry": "$target_geometry"}),
                [("target_mask", "/mask/id")],
            ),
            step(
                Command::Render,
                json!({
                    "document": "$document", "revision": "$base_revision", "long_edge": 800,
                    "overlay": "$target_mask"
                }),
                [],
            ),
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$base_revision", "edits": [{
                        "action": "insert", "node": {
                            "id": "remove_distraction", "type": "remove", "version": 2,
                            "mask": "$target_mask"
                        }
                    }]
                }),
                [("removed_revision", "/revision/id")],
            ),
            compare("$base_revision", "$removed_revision"),
            step(
                Command::Compare,
                json!({
                    "document": "$document", "revision": "$base_revision",
                    "other_revision": "$removed_revision", "mode": "aligned", "region": "$review_region"
                }),
                [],
            ),
        ],
        half_strength: Vec::new(),
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn silhouette_apply(
    id: &'static str,
    operation: &'static str,
    params: Value,
    capture: &'static str,
) -> IntentStep {
    step(
        Command::Apply,
        json!({
            "document": "$document", "base_revision": "$base_revision", "edits": [{
                "action": "insert", "node": {
                    "id": id, "type": operation, "version": 1, "params": params,
                    "mask": "$subject_mask"
                }
            }]
        }),
        [(capture, "/revision/id")],
    )
}

fn silhouette_review(
    revision: &'static str,
    interior: &'static str,
    protected: &'static str,
) -> [IntentStep; 4] {
    [
        compare("$base_revision", revision),
        step(
            Command::Compare,
            json!({
                "document": "$document", "revision": "$base_revision", "other_revision": revision,
                "mode": "aligned", "region": "$edge_region"
            }),
            [],
        ),
        silhouette_measure(revision, "$interior_region", interior),
        silhouette_measure(revision, "$protected_region", protected),
    ]
}

fn silhouette_measure(
    revision: &'static str,
    region: &'static str,
    capture: &'static str,
) -> IntentStep {
    step(
        Command::Measure,
        json!({
            "document": "$document", "revision": revision, "profile": "srgb", "region": region,
            "measurement": {"stage": "output", "black_threshold_srgb8": 3}
        }),
        [(capture, "/measurement")],
    )
}

fn inputs() -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([
        ("document", "Path to an open Quanta document"),
        ("base_revision", "Retained revision from which to branch"),
        (
            "expected_head",
            "Document head observed before editing, for the save step",
        ),
    ])
}

fn save_selected() -> IntentStep {
    step(
        Command::Save,
        json!({
            "document": "$document", "revision": "$selected_revision",
            "expected_head": "$expected_head"
        }),
        [],
    )
}

fn compare(left: &'static str, right: &'static str) -> IntentStep {
    step(
        Command::Compare,
        json!({
            "document": "$document", "revision": left, "other_revision": right,
            "mode": "aligned", "long_edge": 800
        }),
        [],
    )
}

fn step<const N: usize>(
    command: Command,
    arguments: Value,
    captures: [(&'static str, &'static str); N],
) -> IntentStep {
    IntentStep {
        command: command.name(),
        arguments,
        captures: BTreeMap::from(captures),
    }
}

fn refine_detail() -> IntentRecipe {
    let mut inputs = inputs();
    inputs.insert(
        "detail_region",
        "Native output rectangle {x, y, width, height} showing fine detail, a smooth area or a strong edge",
    );
    let review = |revision| {
        step(
            Command::Compare,
            json!({
                "document": "$document", "revision": "$base_revision",
                "other_revision": revision, "region": "$detail_region", "mode": "aligned"
            }),
            [],
        )
    };
    IntentRecipe {
        intent: PhotographicIntent::RefineDetail,
        title: "Refine detail and reduce noise",
        description: "Reduce color speckling and luminance noise before adjusting fine texture and broader local contrast. Lower luminance denoising if pores, eyelashes or fabric weave soften too far. Lower texture if grain becomes prominent, and lower local contrast if a strong edge picks up a light or dark rim. Review each affected area at native resolution and tune the three nodes independently.",
        operation: operation_schema("denoise", 2).expect("registered edge-aware denoise operation"),
        mask_type: None,
        inputs,
        steps: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$base_revision", "edits": [
                        {"action": "insert", "node": {"id": "detail_noise", "type": "denoise", "version": 2,
                            "params": {"luminance": 0.35, "chroma": 0.6}}},
                        {"action": "insert", "after": "detail_noise", "node": {"id": "detail_texture", "type": "texture", "version": 1,
                            "params": {"amount": 0.25}}},
                        {"action": "insert", "after": "detail_texture", "node": {"id": "detail_contrast", "type": "local_contrast", "version": 1,
                            "params": {"amount": 0.3}}}
                    ]
                }),
                [("detail_revision", "/revision/id")],
            ),
            review("$detail_revision"),
        ],
        half_strength: vec![
            step(
                Command::Apply,
                json!({
                    "document": "$document", "base_revision": "$detail_revision", "edits": [
                        {"action": "set", "node_id": "detail_noise", "params": {"luminance": 0.175, "chroma": 0.3}},
                        {"action": "set", "node_id": "detail_texture", "params": {"amount": 0.125}},
                        {"action": "set", "node_id": "detail_contrast", "params": {"amount": 0.15}}
                    ]
                }),
                [("soft_detail_revision", "/revision/id")],
            ),
            review("$soft_detail_revision"),
        ],
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn repair_fine_defects() -> IntentRecipe {
    let mut recipe = local_retouch(
        PhotographicIntent::RepairFineDefects,
        "Repair fine scratches and spots",
        "Trace each thin scratch with a brush in a native-scale regional preview. Place a one-point brush over each small spot and union disconnected marks when they share a repair. Reuse spot geometry across matching sensor grids with the same orientation and framing, creating new masks per document. Inspect coverage over the entire mark and its fringe before applying. Compare at native scale for remaining ends, continuous edges and matching grain. Retrace a missed segment or raise search_radius for a spot with no nearby clean pixels. For a wider object with missing structures, use Remove a distraction.",
        "repair",
        "brush",
        "Brush geometry with narrowly traced points in the regional observation frame. For one spot, use a single point and choose a radius that covers its fringe.",
        json!({"search_radius": 12, "grain": 1}),
    );
    recipe.half_strength = vec![
        step(
            Command::Apply,
            json!({
                "document": "$document", "base_revision": "$retouched_revision",
                "edits": [{"action":"set", "node_id":"local_retouch", "params":{"amount":0.5}}]
            }),
            [("half_revision", "/revision/id")],
        ),
        compare_local_retouch("$half_revision"),
    ];
    recipe
}

fn even_blemish_tone() -> IntentRecipe {
    let mut recipe = local_retouch(
        PhotographicIntent::EvenBlemishTone,
        "Even the tone of a blemish",
        "Use a feathered local exposure correction when surface detail is intact and a blemish is primarily lighter or darker than its surroundings. Match neighboring tone with a small gain and compare at native scale. Check that pores or other fine detail remain visible and that the transition has no halo.",
        "exposure",
        "ellipse",
        "Feathered ellipse or brush geometry in the regional observation frame that follows the tone change.",
        json!({"ev": "$tone_ev"}),
    );
    recipe.inputs.insert("tone_ev", "Exposure correction in stops. Start around +0.15 for a dark mark or -0.15 for a bright mark, then tune against intact nearby tone.");
    recipe
}

fn local_retouch(
    intent: PhotographicIntent,
    title: &'static str,
    description: &'static str,
    operation: &'static str,
    mask_type: &'static str,
    geometry_help: &'static str,
    params: Value,
) -> IntentRecipe {
    let mut inputs = inputs();
    inputs.extend([
        (
            "review_region",
            "Rectangle on the native output grid containing the defect and clean surroundings",
        ),
        ("target_geometry", geometry_help),
    ]);
    IntentRecipe {
        intent,
        title,
        description,
        operation: operation_schema(operation, 1).expect("registered local retouch operation"),
        mask_type: Some(mask_type),
        inputs,
        steps: vec![
            step(
                Command::Render,
                json!({"document":"$document", "revision":"$base_revision", "region":"$review_region"}),
                [("frame", "/frame/id")],
            ),
            step(
                Command::Mask,
                json!({"document":"$document", "frame":"$frame", "geometry":"$target_geometry"}),
                [("target_mask", "/mask/id")],
            ),
            step(
                Command::Render,
                json!({
                    "document":"$document", "revision":"$base_revision", "region":"$review_region",
                    "overlay":"$target_mask"
                }),
                [],
            ),
            step(
                Command::Apply,
                json!({
                    "document":"$document", "base_revision":"$base_revision",
                    "edits":[{"action":"insert", "node":{
                        "id":"local_retouch", "type":operation, "version":1, "params":params, "mask":"$target_mask"
                    }}]
                }),
                [("retouched_revision", "/revision/id")],
            ),
            compare_local_retouch("$retouched_revision"),
        ],
        half_strength: Vec::new(),
        texture_preserving: Vec::new(),
        save: save_selected(),
    }
}

fn compare_local_retouch(revision: &'static str) -> IntentStep {
    step(
        Command::Compare,
        json!({
            "document":"$document", "revision":"$base_revision", "other_revision":revision,
            "mode":"aligned", "region":"$review_region"
        }),
        [],
    )
}
