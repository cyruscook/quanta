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
use quanta_store::{InferenceRecord, ReviewComment, ReviewItemRequest, Source, Store};
use serde_json::{Value, json};

fn create(root: &Path, renderer: &str) -> Store {
    let bytes = b"the photographic source";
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
        interpretation_override: None,
        metadata: json!({"test": true}),
    };
    let mut recipe = Recipe::new(identity);
    recipe.renderer_version = renderer.into();
    Store::create(root.join("document"), source, bytes, recipe).unwrap()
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
fn a_review_retains_explicit_comparisons_across_branches() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let original = store.read().unwrap().head;
    let left = store
        .apply(&original, &[exposure("left", 0.3, None)])
        .unwrap();
    let right = store
        .apply(&original, &[exposure("right", 0.8, None)])
        .unwrap();
    let candidate = store
        .apply(&left.id, &[exposure("candidate", 0.2, None)])
        .unwrap();
    let comparisons = vec![
        ReviewItemRequest {
            candidate_revision: candidate.id.clone(),
            baseline_revision: right.id.clone(),
        },
        ReviewItemRequest {
            candidate_revision: right.id.clone(),
            baseline_revision: left.id.clone(),
        },
    ];
    let mut invalid = comparisons.clone();
    invalid[1].baseline_revision = "a".repeat(64);
    let before = store.read().unwrap();
    let error = store.create_review(None, invalid).unwrap_err();
    assert_eq!(error.code, "revision_not_found");
    assert_eq!(error.field.as_deref(), Some("items.1.baseline_revision"));
    assert_eq!(store.read().unwrap(), before);

    let barrier = Barrier::new(2);
    let review = thread::scope(|scope| {
        scope.spawn(|| {
            barrier.wait();
            Store::open(store.root())
                .unwrap()
                .save(&right.id, &original)
                .unwrap();
        });
        barrier.wait();
        store
            .create_review(Some("  Side-by-side  ".into()), comparisons)
            .unwrap()
    });
    let reopened = Store::open(store.root()).unwrap().read().unwrap();
    assert_eq!(reopened.head, right.id);
    assert_eq!(
        reopened.revision(&candidate.id).unwrap().parent.as_deref(),
        Some(left.id.as_str())
    );
    assert_eq!(review.items[0].baseline_revision, right.id);
    assert_eq!(review.items[1].baseline_revision, left.id);
    assert_ne!(review.items[0].id, review.items[1].id);
    assert_eq!(review.title.as_deref(), Some("Side-by-side"));
    assert_eq!(reopened.review(&review.id).unwrap(), &review);
}

#[test]
fn only_complete_bound_feedback_is_read_and_preserved_in_snapshots() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let manifest = store.read().unwrap();
    let candidate = store
        .apply(&manifest.head, &[exposure("candidate", 0.3, None)])
        .unwrap();
    let comparison = ReviewItemRequest {
        candidate_revision: candidate.id,
        baseline_revision: manifest.head,
    };
    let review = store
        .create_review(None, vec![comparison.clone(), comparison])
        .unwrap();
    let folder = store.root().join("review");
    fs::create_dir(&folder).unwrap();
    let target = folder.join(format!("feedback-{}.json", review.id));
    fs::write(
        folder.join(format!("draft-{}.json", review.id)),
        "unfinished",
    )
    .unwrap();
    fs::write(&target, "").unwrap();
    assert_eq!(
        store
            .read_review_submission(&manifest.project_id, &review)
            .unwrap(),
        None
    );

    let mut receipt = json!({
        "version": 1, "project_id": manifest.project_id, "review_id": review.id,
        "comments": [{"item_id": review.items[0].id, "comment": "Lift the shadows."}]
    });
    fs::write(&target, serde_json::to_vec(&receipt).unwrap()).unwrap();
    assert_eq!(
        store
            .read_review_submission(&manifest.project_id, &review)
            .unwrap_err()
            .code,
        "invalid_review_submission"
    );
    receipt["comments"]
        .as_array_mut()
        .unwrap()
        .push(json!({"item_id": review.items[1].id, "comment": ""}));
    receipt["review_id"] = json!("b".repeat(64));
    fs::write(&target, serde_json::to_vec(&receipt).unwrap()).unwrap();
    assert_eq!(
        store
            .read_review_submission(&manifest.project_id, &review)
            .unwrap_err()
            .code,
        "invalid_review_submission"
    );

    receipt["review_id"] = json!(review.id);
    let staged = folder.join("staged.json");
    fs::write(&staged, serde_json::to_vec(&receipt).unwrap()).unwrap();
    fs::rename(&staged, &target).unwrap();
    let actual = store
        .read_review_submission(&manifest.project_id, &review)
        .unwrap()
        .unwrap();
    assert_eq!(actual.comments[0].comment, "Lift the shadows.");
    assert_eq!(actual.comments[1].comment, "");

    let snapshot = store
        .snapshot(directory.path().join("copy.quanta"), false)
        .unwrap();
    assert_eq!(
        snapshot.read().unwrap().review(&review.id).unwrap(),
        &review
    );
    assert_eq!(
        snapshot
            .read_review_submission(&manifest.project_id, &review)
            .unwrap(),
        Some(actual)
    );
}

#[test]
fn competing_review_submissions_leave_one_complete_record() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let head = store.read().unwrap().head;
    let review = store
        .create_review(
            None,
            vec![ReviewItemRequest {
                candidate_revision: head.clone(),
                baseline_revision: head,
            }],
        )
        .unwrap();
    let manifest = store.read().unwrap();
    let barrier = Barrier::new(2);
    let submissions = thread::scope(|scope| {
        let (store, manifest, review, barrier) = (&store, &manifest, &review, &barrier);
        let submit = |comment: &'static str| {
            scope.spawn(move || {
                let comments = vec![ReviewComment {
                    item_id: review.items[0].id.clone(),
                    comment: comment.to_owned(),
                }];
                let store = Store::open(store.root()).unwrap();
                barrier.wait();
                store
                    .publish_review_submission(&manifest.project_id, review, comments)
                    .unwrap()
            })
        };
        let first = submit("Lift the shadows");
        let second = submit("Cool the highlights");
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert_eq!(submissions[0], submissions[1]);
    assert!(submissions[0].submitted_at_ms.is_some());
    assert_eq!(
        store
            .read_review_submission(&manifest.project_id, &review)
            .unwrap(),
        Some(submissions[0].clone()),
    );
    assert_eq!(store.read().unwrap(), manifest);
}

#[test]
fn embedded_source_survives_moving_the_document_and_is_verified_on_read() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let original = store.read().unwrap();
    let moved = directory.path().join("renamed.quanta");
    fs::rename(store.root(), &moved).unwrap();

    let store = Store::open(&moved).unwrap();
    assert_eq!(store.read().unwrap(), original);
    assert_eq!(
        store.read_source(&original.source).unwrap(),
        b"the photographic source"
    );
    let too_large = store.read_source_limited_from(&original, 1).unwrap_err();
    assert_eq!(too_large.code, "object_too_large");
    assert_eq!(too_large.field.as_deref(), Some("source"));
    assert_eq!(too_large.details["limit"], 1);

    let path = store.source_path(&original.source).unwrap();
    fs::write(&path, b"different bytes").unwrap();
    assert_eq!(
        store.read_source(&original.source).unwrap_err().code,
        "blob_digest_mismatch"
    );
    fs::remove_file(path).unwrap();
    assert_eq!(
        store.read_source(&original.source).unwrap_err().code,
        "blob_missing"
    );
}

#[test]
fn materialized_mask_and_key_survive_reopen_and_enter_recipe_identity() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let manifest = store.read().unwrap();
    let coverage = [128];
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
    let raster = store.put_blob(&[255]).unwrap();
    let fingerprint = base.source.identity.fingerprint();
    let frame = Frame {
        id: digest_json(&("frame", &base.head)),
        source_fingerprint: fingerprint.clone(),
        revision: base.head.clone(),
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
    let make_mask = |id: &str, kind| Mask {
        id: digest_json(id),
        source_fingerprint: fingerprint.clone(),
        frame: frame.id.clone(),
        source_to_frame: frame.source_to_frame,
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
    let (target, replacement, raster_mask, luma, sampling) = (
        digest_json("target"),
        digest_json("replacement"),
        digest_json("raster"),
        digest_json("luma"),
        digest_json("sampling"),
    );
    store
        .transact(|manifest| {
            manifest.frames.insert(frame.id.clone(), frame.clone());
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
                        left: raster_mask.clone(),
                        right: luma.clone(),
                    },
                ),
            ] {
                manifest.masks.insert(mask.id.clone(), mask);
            }
            Ok(())
        })
        .unwrap();

    let insert = serde_json::from_value(json!({
        "action": "insert", "node": {"id": "spot", "type": "remove", "version": 1,
            "mask": target, "params": {"sampling_mask": sampling, "protection_mask": raster_mask}}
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
            target,
            sampling,
            raster_mask.clone(),
            luma,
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

    {
        let error = store
            .apply(
                &candidate.id,
                &[Edit::Set {
                    node_id: "spot".into(),
                    params: [("protection_mask".into(), json!(digest_json("missing")))].into(),
                }],
            )
            .unwrap_err();
        assert_eq!(error.code, "mask_not_found");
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
                    mask: Some(replacement.clone()),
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
        [replacement.clone(), raster_mask, raster].into()
    );
    assert_eq!(child.recipe.operations[0].id, "spot");
    assert_eq!(
        child.recipe.operations[0].mask.as_deref(),
        Some(replacement.as_str())
    );
    assert_eq!(child.recipe.operations[1], candidate.recipe.operations[1]);
    assert_eq!(manifest.revision(&candidate.id).unwrap(), &candidate);

    let regional = serde_json::from_value(json!({
        "action": "insert", "node": {"id": "pole", "type": "remove", "version": 2,
            "mask": replacement, "params": {"donor_regions": [
                {"target_mask": candidate.recipe.operations[0].mask,
                 "sampling_mask": candidate.recipe.operations[0].params["sampling_mask"]}
            ]}}
    }))
    .unwrap();
    let regional = store.apply(&base.head, &[regional]).unwrap();
    let mut expected = pins.clone();
    expected.insert(replacement.clone());
    assert_eq!(regional.recipe.dependencies, expected);
    let manifest = store.read().unwrap();
    let error = store
        .apply(
            &regional.id,
            &[Edit::Set {
                node_id: "pole".into(),
                params: [(
                    "donor_regions".into(),
                    json!([{"target_mask": replacement, "sampling_mask": digest_json("missing")}]),
                )]
                .into(),
            }],
        )
        .unwrap_err();
    assert_eq!(error.code, "mask_not_found");
    assert_eq!(
        error.field.as_deref(),
        Some("params.donor_regions[0].sampling_mask")
    );
    assert_eq!(store.read().unwrap(), manifest);
}

fn root_record(store: &Store) -> Value {
    serde_json::from_slice(&fs::read(store.root().join("manifest.json")).unwrap()).unwrap()
}

fn object_path(store: &Store, digest: &str) -> std::path::PathBuf {
    store
        .root()
        .join("objects/sha256")
        .join(&digest[..2])
        .join(&digest[2..4])
        .join(digest)
}

#[test]
fn root_is_small_and_every_commit_keeps_prior_catalog_immutable() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let initial = root_record(&store);
    assert_eq!(initial["version"], quanta_store::CAS_MANIFEST_VERSION);
    assert_eq!(initial["generation"], 1);
    assert!(initial.get("revisions").is_none());
    let prior_root = initial["root"].as_str().unwrap();
    let prior_path = object_path(&store, prior_root);
    let prior_bytes = fs::read(&prior_path).unwrap();
    assert_eq!(sha256(&prior_bytes), prior_root);
    let parsed: Value = serde_json::from_slice(&prior_bytes).unwrap();
    assert_eq!(parsed["type"], "catalog");
    let head = store.read().unwrap().head;
    store.save(&head, &head).unwrap();
    assert_eq!(initial, root_record(&store));
    let candidate = store.apply(&head, &[exposure("lift", 0.3, None)]).unwrap();
    let second = root_record(&store);
    assert_eq!(second["generation"], 2);
    assert_ne!(second["root"], initial["root"]);
    store.set_revision_label(&candidate.id, "Lighter").unwrap();
    assert_eq!(root_record(&store)["generation"], 3);
    assert_eq!(fs::read(prior_path).unwrap(), prior_bytes);
}

#[test]
fn failed_backup_does_not_publish_or_overwrite_a_destination() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let occupied = directory.path().join("existing.quanta");
    fs::create_dir(&occupied).unwrap();
    fs::write(occupied.join("sentinel"), b"owned independently").unwrap();
    assert_eq!(
        store.snapshot(&occupied, false).unwrap_err().code,
        "destination_exists"
    );
    assert_eq!(
        fs::read(occupied.join("sentinel")).unwrap(),
        b"owned independently"
    );
    let manifest = store.read().unwrap();
    let source_path = store.source_path_from(&manifest).unwrap();
    fs::write(source_path, b"corrupt").unwrap();
    let incomplete = directory.path().join("incomplete.quanta");
    assert_eq!(store.verify().unwrap_err().code, "blob_digest_mismatch");
    assert_eq!(
        store.snapshot(&incomplete, false).unwrap_err().code,
        "blob_digest_mismatch"
    );
    assert!(!incomplete.exists());
}

#[test]
fn backup_and_restore_capture_authority_and_selected_reviews() {
    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let before = store.read().unwrap();
    let fingerprint = before.source.identity.fingerprint();
    let frame = Frame {
        id: digest_json(&("frame", &before.head)),
        source_fingerprint: fingerprint.clone(),
        revision: before.head.clone(),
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
    let raster = store.put_blob(&[128]).unwrap();
    let mask = Mask {
        id: digest_json(&("mask", &frame.id, &raster)),
        source_fingerprint: fingerprint.clone(),
        frame: frame.id.clone(),
        source_to_frame: frame.source_to_frame,
        geometry: None,
        kind: MaskKind::Raster {
            digest: raster.clone(),
            width: 1,
            height: 1,
        },
    };
    let before_update = root_record(&store);
    let error = store
        .transact(|manifest| {
            manifest.frames.insert(frame.id.clone(), frame.clone());
            let invalid_raster = Mask {
                kind: MaskKind::Raster {
                    digest: "0".repeat(64),
                    width: 1,
                    height: 1,
                },
                ..mask.clone()
            };
            manifest.masks.insert(mask.id.clone(), invalid_raster);
            Ok(())
        })
        .unwrap_err();
    assert_eq!(error.code, "blob_missing");
    assert_eq!(root_record(&store), before_update);
    store
        .transact(|manifest| {
            manifest.frames.insert(frame.id.clone(), frame.clone());
            manifest.masks.insert(mask.id.clone(), mask.clone());
            Ok(())
        })
        .unwrap();
    let pixels = hex::decode(concat!(
        "89504e470d0a1a0a0000000d4948445200000001000000010804000000b51c0c02",
        "0000000b4944415478da6364f80f00010501012718e3660000000049454e44ae426082"
    ))
    .unwrap();
    let cached = store.root().join("cache");
    fs::create_dir(&cached).unwrap();
    let digest = sha256(&pixels);
    let receipt = format!("preview-{}.json", before.head);
    let png = format!("{digest}.png");
    fs::write(cached.join(&png), &pixels).unwrap();
    let preview = json!({
        "version": 1, "revision": before.head, "renderer_version": RENDERER_VERSION,
        "source_digest": before.source.identity.digest, "source_fingerprint": fingerprint,
        "width": 1, "height": 1, "profile": "srgb-v1", "digest": digest, "frame": frame.id,
    });
    fs::write(cached.join(&receipt), serde_json::to_vec(&preview).unwrap()).unwrap();
    fs::write(cached.join("discard-me"), b"unrelated cache").unwrap();

    let backup = store
        .snapshot_with_reviews(
            directory.path().join("backup.quanta"),
            false,
            std::slice::from_ref(&before.head),
        )
        .unwrap();
    assert_eq!(backup.verify().unwrap().masks, 1);
    assert_eq!(backup.read_raster(&mask).unwrap(), [128]);
    assert_eq!(backup.read().unwrap(), store.read().unwrap());
    assert!(!backup.root().join("cache").exists());
    assert_eq!(
        fs::read(backup.root().join("review").join(&png)).unwrap(),
        pixels
    );
    let review: Value =
        serde_json::from_slice(&fs::read(backup.root().join("review").join(&receipt)).unwrap())
            .unwrap();
    assert_eq!(review, preview);

    let restored = backup
        .snapshot_with_reviews(
            directory.path().join("restored.quanta"),
            false,
            &[before.head],
        )
        .unwrap();
    assert_eq!(restored.read().unwrap(), store.read().unwrap());
    assert_eq!(restored.read_raster(&mask).unwrap(), [128]);
    assert_eq!(
        fs::read(restored.root().join("review").join(png)).unwrap(),
        pixels
    );
}

#[test]
fn linked_source_requires_authorization_and_can_be_relinked_or_bundled() {
    use quanta_store::SourceStorage;

    let directory = tempfile::tempdir().unwrap();
    let template = create(directory.path(), RENDERER_VERSION);
    let template_manifest = template.read().unwrap();
    let original = directory.path().join("original.jpg");
    let replacement = directory.path().join("replacement.jpg");
    let content = template.read_source_from(&template_manifest).unwrap();
    fs::write(&original, &content).unwrap();
    fs::write(&replacement, &content).unwrap();
    let replacement = replacement.canonicalize().unwrap();
    let store = Store::create_with_storage(
        directory.path().join("linked.quanta"),
        template_manifest.source.clone(),
        &content,
        template_manifest
            .revision(&template_manifest.head)
            .unwrap()
            .recipe
            .clone(),
        SourceStorage::Linked {
            locator: original.clone(),
        },
    )
    .unwrap();
    let before = store.read().unwrap();
    assert!(!object_path(&store, &before.source.identity.digest).exists());
    let reopened = Store::open(store.root()).unwrap();
    assert_eq!(
        reopened.read_source_from(&before).unwrap_err().code,
        "source_unavailable"
    );
    assert_eq!(
        reopened.relink(&replacement).unwrap().source_storage,
        SourceStorage::Linked {
            locator: replacement.clone()
        }
    );
    assert_eq!(
        reopened.guard_source(&before, || Ok(())).unwrap_err().code,
        "source_conflict"
    );
    let authorized = reopened.authorize_linked_source(&replacement).unwrap();
    assert!(authorized.verify().unwrap().source_verified);
    let linked_copy = authorized
        .snapshot(directory.path().join("linked-copy.quanta"), false)
        .unwrap();
    assert_eq!(
        linked_copy.read().unwrap().source_storage,
        SourceStorage::Linked {
            locator: replacement.clone()
        }
    );
    fs::write(&replacement, b"changed").unwrap();
    assert_eq!(
        authorized.verify().unwrap_err().code,
        "source_digest_mismatch"
    );
    fs::write(&replacement, &content).unwrap();
    let bundled = authorized
        .snapshot(directory.path().join("bundled.quanta"), true)
        .unwrap();
    fs::remove_file(&replacement).unwrap();
    assert!(bundled.verify().unwrap().source_verified);
    let bundled_manifest = bundled.read().unwrap();
    assert_eq!(
        bundled_manifest.source_storage,
        SourceStorage::Managed {
            byte_length: Some(content.len() as u64),
            provenance: Some(replacement)
        }
    );
    assert_eq!(
        bundled.read_source_from(&bundled_manifest).unwrap(),
        content
    );
}

#[cfg(unix)]
#[test]
fn document_objects_cannot_redirect_to_symlinks() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let store = create(directory.path(), RENDERER_VERSION);
    let manifest = store.read().unwrap();
    let payload = store.source_path_from(&manifest).unwrap();
    let outside = directory.path().join("outside");
    fs::rename(&payload, &outside).unwrap();
    symlink(&outside, &payload).unwrap();
    assert_eq!(
        store.read_source_from(&manifest).unwrap_err().code,
        "store_io"
    );
    assert_eq!(fs::read(outside).unwrap(), b"the photographic source");
}
