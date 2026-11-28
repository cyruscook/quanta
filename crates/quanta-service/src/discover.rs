use std::collections::BTreeMap;

use quanta_core::{RENDERER_VERSION, operation_schema};
use quanta_store::Store;
use serde_json::{Value, json};

use crate::{
    Command, DiscoverRequest, DiscoverResult, Error, IntentRecipe, IntentStep, PhotographicIntent,
    Result, Service, legacy,
};

impl Service {
    pub fn discover(&self, request: DiscoverRequest) -> Result<DiscoverResult> {
        let recipe = warm_highlights();
        let (renderer_version, revision, supported) = if let Some(document) = request.document {
            let manifest = Store::open(&document)?.read()?;
            let revision =
                manifest.revision(request.revision.as_deref().unwrap_or(&manifest.head))?;
            (
                revision.recipe.renderer_version.clone(),
                Some(revision.id.clone()),
                legacy::supports_operation(&revision.recipe, &recipe.operation)
                    && recipe
                        .operation
                        .domains
                        .contains(&revision.recipe.source.interpretation.domain),
            )
        } else if request.revision.is_some() {
            return Err(
                Error::new("invalid_request", "A revision requires a document").field("revision"),
            );
        } else {
            (RENDERER_VERSION.to_owned(), None, true)
        };

        let recipes = if supported && request.intent.is_none_or(|intent| intent == recipe.intent) {
            vec![recipe]
        } else {
            Vec::new()
        };
        Ok(DiscoverResult {
            renderer_version,
            revision,
            recipes,
        })
    }
}

pub(crate) fn warm_highlights() -> IntentRecipe {
    IntentRecipe {
        intent: PhotographicIntent::WarmHighlights,
        title: "Warm the highlights",
        description: "Raise red and lower blue in bright areas with a linear RGB matrix and a feathered luminance mask from the base revision. Adjust the luminance range for the photograph and compare before saving.",
        operation: operation_schema("rgb_matrix", 1).expect("registered RGB matrix operation"),
        mask_type: "luminance_range",
        inputs: BTreeMap::from([
            ("document", "Path to an open Quanta document"),
            (
                "base_revision",
                "Retained revision from which to branch and sample luminance",
            ),
            (
                "expected_head",
                "Document head observed before editing, for the save step",
            ),
        ]),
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
        save: step(
            Command::Save,
            json!({
                "document": "$document", "revision": "$selected_revision",
                "expected_head": "$expected_head"
            }),
            [],
        ),
    }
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
