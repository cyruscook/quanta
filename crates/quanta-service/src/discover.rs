use std::collections::BTreeMap;

use quanta_core::{RENDERER_VERSION, operation_schema, operation_schema_for_renderer};
use quanta_store::Store;
use serde_json::{Value, json};

use crate::{
    Command, DiscoverRequest, DiscoverResult, Error, IntentRecipe, IntentStep, PhotographicIntent,
    Result, Service,
};

impl Service {
    pub fn discover(&self, request: DiscoverRequest) -> Result<DiscoverResult> {
        let mut recipes = intent_recipes()
            .into_iter()
            .filter(|recipe| request.intent.is_none_or(|intent| intent == recipe.intent))
            .collect::<Vec<_>>();
        let (renderer_version, revision) = if let Some(document) = request.document {
            let manifest = Store::open(&document)?.read()?;
            let revision =
                manifest.revision(request.revision.as_deref().unwrap_or(&manifest.head))?;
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
}

pub(crate) fn intent_recipes() -> [IntentRecipe; 5] {
    [
        warm_highlights(),
        quiet_greens(),
        make_silhouette(),
        remove_distraction(),
        roll_off_highlights(),
    ]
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
