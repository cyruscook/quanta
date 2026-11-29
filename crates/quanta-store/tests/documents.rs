use std::{
    fs,
    path::Path,
    sync::{Arc, Barrier},
    thread,
};

use quanta_core::{
    Alpha, Edit, Error, Frame, InputDomain, Interpretation, Mask, MaskKind, MaskOperation,
    PlanStepKind, RENDERER_VERSION, Recipe, Rect, SourceIdentity, Transfer, digest_json, sha256,
};
use quanta_store::{InferenceRecord, Source, Store};
use serde_json::{Value, json};

fn create(root: &Path, renderer: &str) -> Store {
    let bytes = b"the photographic source";
    let locator = root.join("source");
    fs::write(&locator, bytes).unwrap();
    let identity = SourceIdentity {
        digest: sha256(bytes),
        plane: 0,
        interpretation: Interpretation {
            domain: InputDomain::DisplayReferred,
            width: 40,
            height: 20,
            orientation: 1,
            bit_depth: 8,
            profile: "srgb".into(),
            transfer: Transfer::Srgb,
            alpha: Alpha::None,
            decoder: "test".into(),
        },
    };
    let source = Source {
        identity: identity.clone(),
        locator,
        interpretation_override: None,
        metadata: json!({"test": true}),
    };
    let mut recipe = Recipe::new(identity);
    recipe.renderer_version = renderer.into();
    Store::create(root.join("document"), source, recipe).unwrap()
}

fn exposure(id: &str, ev: f64, mask: Option<&str>) -> Edit {
    serde_json::from_value(json!({
        "action": "insert", "node": {
            "id": id, "type": "exposure", "version": 1, "params": {"ev": ev}, "mask": mask
        }
    }))
    .unwrap()
}

#[test]
fn a_bad_second_edit_does_not_publish_the_first_edit() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let before = store.read().unwrap();
    let error = store
        .apply(
            &before.head,
            &[exposure("valid", 0.25, None), exposure("bad", 85.0, None)],
        )
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("params.ev"));
    assert_eq!(error.node_id.as_deref(), Some("bad"));
    assert_eq!(error.details["edit_index"], 1);
    assert_eq!(store.read().unwrap(), before);

    let error = store
        .apply_checked(&before.head, &[exposure("valid", 0.25, None)], |_| {
            Err(Error::new("validate_failed", "Rejected by renderer"))
        })
        .unwrap_err();
    assert_eq!(error.code, "validate_failed");
    assert_eq!(store.read().unwrap(), before);
}

#[test]
fn competing_saves_keep_both_candidates_and_have_one_winner() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let head = store.read().unwrap().head;
    let first = store.apply(&head, &[exposure("left", 0.25, None)]).unwrap();
    let second = store
        .apply(&head, &[exposure("right", 0.75, None)])
        .unwrap();
    assert_eq!(
        store.apply(&head, &[exposure("left", 0.25, None)]).unwrap(),
        first
    );

    let barrier = Arc::new(Barrier::new(2));
    let saves: Vec<_> = [&first, &second]
        .into_iter()
        .map(|revision| {
            let id = revision.id.clone();
            let root = store.root().to_path_buf();
            let head = head.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                let store = Store::open(root).unwrap();
                barrier.wait();
                store.save(&id, &head)
            })
        })
        .collect();
    let results: Vec<_> = saves.into_iter().map(|save| save.join().unwrap()).collect();
    let winner = results
        .iter()
        .find_map(|result| result.as_ref().ok())
        .unwrap();
    let conflict = results
        .iter()
        .find_map(|result| result.as_ref().err())
        .unwrap();
    let manifest = store.read().unwrap();
    assert_eq!(manifest.head, winner.id);
    assert_eq!(conflict.code, "head_conflict");
    assert_eq!(conflict.details["observed_head"], winner.id);
    assert_eq!(manifest.revision(&first.id).unwrap(), &first);
    assert_eq!(manifest.revision(&second.id).unwrap(), &second);
}

#[test]
fn concurrent_save_and_label_preserve_both_updates() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let head = store.read().unwrap().head;
    let edits = [exposure("candidate", 0.25, None)];
    let candidate = store.apply(&head, &edits).unwrap();
    let barrier = Barrier::new(2);

    thread::scope(|scope| {
        scope.spawn(|| {
            barrier.wait();
            let writer = Store::open(store.root()).unwrap();
            writer.save(&candidate.id, &head).unwrap();
        });
        barrier.wait();
        let labelled = store
            .set_revision_label(&candidate.id, "Warm highlights")
            .unwrap();
        assert_eq!(labelled.label.as_deref(), Some("Warm highlights"));
    });

    let manifest = store.read().unwrap();
    assert_eq!(manifest.head, candidate.id);
    let labelled = manifest.revision(&candidate.id).unwrap();
    assert_eq!(labelled.label.as_deref(), Some("Warm highlights"));
    assert_eq!(labelled.recipe_digest, candidate.recipe_digest);
    assert_eq!(store.apply(&head, &edits).unwrap(), *labelled);
    assert_eq!(store.read().unwrap(), manifest);
}

#[test]
fn legacy_manifest_is_describable_and_can_migrate_without_overwriting_history() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), "0.0.0");
    let reopened = Store::open(store.root()).unwrap();
    let manifest = reopened.read().unwrap();
    let legacy = manifest.revision(&manifest.head).unwrap();
    let error = legacy.recipe.require_renderer().unwrap_err();
    assert_eq!(error.code, "renderer_unavailable");
    assert_eq!(error.details["required_renderer_version"], "0.0.0");

    let candidate = reopened.migrate(&legacy.id).unwrap();
    assert!(candidate.recipe.renderer_available());
    assert_eq!(candidate.parent.as_deref(), Some(legacy.id.as_str()));
    assert_ne!(candidate.recipe_digest, legacy.recipe_digest);
    let manifest = reopened.read().unwrap();
    assert_eq!(manifest.head, legacy.id);
    assert_eq!(manifest.revision(&legacy.id).unwrap(), legacy);

    let labelled = reopened
        .set_revision_label(&candidate.id, "Migrated candidate")
        .unwrap();
    assert_eq!(reopened.migrate(&legacy.id).unwrap(), labelled);
}

#[test]
fn relink_rejects_mismatches_and_preserves_source_identity() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let original = store.verify_source().unwrap();
    let replacement = directory.path().join("renamed");
    fs::rename(&original.locator, &replacement).unwrap();
    fs::write(&original.locator, b"different bytes").unwrap();

    let error = store.verify_source().unwrap_err();
    assert_eq!(error.code, "source_digest_mismatch");
    let error = store.relink(original.locator.clone()).unwrap_err();
    assert_eq!(error.code, "source_digest_mismatch");
    assert_eq!(store.read().unwrap().source, original);

    let source = store.relink(replacement).unwrap();
    assert_eq!(source.identity, original.identity);
    assert_eq!(source.metadata, original.metadata);
    assert_eq!(store.verify_source().unwrap(), source);
}

#[test]
fn materialized_mask_and_key_survive_reopen_and_enter_recipe_identity() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let manifest = store.read().unwrap();
    let coverage = 0.5_f32.to_le_bytes();
    let digest = store.put_blob(&coverage).unwrap();
    let source_fingerprint = manifest.source.identity.fingerprint();
    let frame = Frame {
        id: digest_json(&("frame", &manifest.head)),
        source_fingerprint: source_fingerprint.clone(),
        revision: manifest.head.clone(),
        width: 1,
        height: 1,
        region: Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
        full_width: 1,
        full_height: 1,
        source_to_frame: Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        geometry: None,
    };
    let mask = Mask {
        id: digest_json(&(&frame.id, &digest)),
        source_fingerprint,
        frame: frame.id.clone(),
        source_to_frame: frame.source_to_frame,
        geometry: None,
        kind: MaskKind::Raster {
            digest: digest.clone(),
            width: 1,
            height: 1,
        },
    };
    let record = InferenceRecord {
        request_digest: digest_json("inference request"),
        mask_ids: vec![mask.id.clone()],
        metadata: Value::Null,
    };
    let before = store.read().unwrap();
    let aborted = store.transact(|manifest| {
        manifest.frames.insert(frame.id.clone(), frame.clone());
        manifest.masks.insert(mask.id.clone(), mask.clone());
        manifest.inferences.insert("key".into(), record.clone());
        Err::<(), _>(Error::new("interrupted", "Aborted transaction"))
    });
    assert_eq!(aborted.unwrap_err().code, "interrupted");
    assert_eq!(store.read().unwrap(), before);

    store
        .transact(|manifest| {
            manifest.frames.insert(frame.id.clone(), frame.clone());
            manifest.masks.insert(mask.id.clone(), mask.clone());
            manifest.inferences.insert("key".into(), record.clone());
            Ok(())
        })
        .unwrap();
    let revision = store
        .apply(&manifest.head, &[exposure("local", 1.0, Some(&mask.id))])
        .unwrap();
    assert!(revision.recipe.dependencies.contains(&digest));
    assert!(revision.recipe.dependencies.contains(&mask.id));
    store.save(&revision.id, &manifest.head).unwrap();

    let reopened = Store::open(store.root()).unwrap();
    let manifest = reopened.read().unwrap();
    assert_eq!(manifest.head, revision.id);
    assert_eq!(manifest.inferences.get("key"), Some(&record));
    assert_eq!(manifest.mask(&mask.id).unwrap(), &mask);
    assert_eq!(reopened.read_blob(&digest).unwrap(), coverage);
}

#[test]
fn removal_pins_auxiliary_mask_dependencies_and_updates_them_atomically() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let base = store.read().unwrap();
    let raster = store.put_blob(&1.0_f32.to_le_bytes()).unwrap();
    let fingerprint = base.source.identity.fingerprint();
    let make_mask = |id: &str, kind| Mask {
        id: id.into(),
        source_fingerprint: fingerprint.clone(),
        frame: "observed".into(),
        source_to_frame: Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        geometry: None,
        kind,
    };
    let rectangle = MaskKind::Rectangle {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
        feather: 0.0,
    };
    let foreign = Mask {
        source_fingerprint: "another-source".into(),
        ..make_mask("foreign", rectangle.clone())
    };
    store
        .transact(|manifest| {
            for mask in [
                make_mask("target", rectangle.clone()),
                make_mask("replacement", rectangle),
                make_mask(
                    "raster",
                    MaskKind::Raster {
                        digest: raster.clone(),
                        width: 1,
                        height: 1,
                    },
                ),
                make_mask(
                    "luma",
                    MaskKind::LuminanceRange {
                        min: 0.0,
                        max: 1.0,
                        feather: 0.0,
                        upstream_revision: base.head.clone(),
                    },
                ),
                make_mask(
                    "sampling",
                    MaskKind::Combine {
                        operation: MaskOperation::Union,
                        left: "raster".into(),
                        right: "luma".into(),
                    },
                ),
                foreign,
            ] {
                manifest.masks.insert(mask.id.clone(), mask);
            }
            Ok(())
        })
        .unwrap();

    let insert = serde_json::from_value(json!({
        "action": "insert", "node": {"id": "spot", "type": "remove", "version": 1,
            "mask": "target", "params": {"sampling_mask": "sampling", "protection_mask": "raster"}}
    }))
    .unwrap();
    let later = serde_json::from_value(json!({
        "action": "insert", "node": {"id": "later", "type": "denoise", "version": 1}
    }))
    .unwrap();
    let candidate = store.apply(&base.head, &[insert, later]).unwrap();
    let base_digest = &base.revision(&base.head).unwrap().recipe_digest;
    let pins = &candidate.recipe.dependencies;
    assert_eq!(
        pins,
        &[
            "target".into(),
            "sampling".into(),
            "raster".into(),
            "luma".into(),
            raster.clone(),
            base_digest.clone(),
        ]
        .into()
    );
    let manifest = store.read().unwrap();
    let plan = manifest.resolve_plan(&candidate.recipe).unwrap();
    let step = plan
        .steps
        .iter()
        .find(|step| {
            matches!(&step.kind,
                PlanStepKind::Operation { node, .. } if node.kind == "remove"
            )
        })
        .unwrap();
    assert!(pins.is_subset(&step.dependencies));
    assert!(step.dependencies.contains(&base.head));

    for (mask, code) in [("missing", "mask_not_found"), ("foreign", "frame_mismatch")] {
        let error = store
            .apply(
                &candidate.id,
                &[Edit::Set {
                    node_id: "spot".into(),
                    params: [("protection_mask".into(), json!(mask))].into(),
                }],
            )
            .unwrap_err();
        assert_eq!(error.code, code);
        assert_eq!(error.field.as_deref(), Some("params.protection_mask"));
        assert_eq!(error.node_id.as_deref(), Some("spot"));
        assert_eq!(store.read().unwrap(), manifest);
    }
    let error = store
        .apply(
            &candidate.id,
            &[Edit::SetMask {
                node_id: "spot".into(),
                mask: None,
            }],
        )
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("mask"));
    assert_eq!(store.read().unwrap(), manifest);

    let child = store
        .apply(
            &candidate.id,
            &[
                Edit::SetMask {
                    node_id: "spot".into(),
                    mask: Some("replacement".into()),
                },
                Edit::Set {
                    node_id: "spot".into(),
                    params: [("sampling_mask".into(), Value::Null)].into(),
                },
            ],
        )
        .unwrap();
    assert_eq!(
        child.recipe.dependencies,
        ["replacement".into(), "raster".into(), raster].into()
    );
    assert_eq!(child.recipe.operations[0].id, "spot");
    assert_eq!(
        child.recipe.operations[0].mask.as_deref(),
        Some("replacement")
    );
    assert_eq!(child.recipe.operations[1], candidate.recipe.operations[1]);
    assert_eq!(manifest.revision(&candidate.id).unwrap(), &candidate);
}
