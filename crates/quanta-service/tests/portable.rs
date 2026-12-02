#![cfg(feature = "native")]

use std::{
    fs,
    path::{Path, PathBuf},
};

use quanta_core::sha256;
use quanta_service::{Command, Error, Service, portable};
use quanta_store::{
    Manifest,
    portable::{PreparedPublication, prepare_publication, read_publication},
};
use serde_json::{Value, json};

const SOURCE: &[u8] = include_bytes!("../../../tests/fixtures/orientation/portrait-6.jpg");

fn object_path(root: &Path, digest: &str) -> PathBuf {
    root.join("objects/sha256")
        .join(&digest[..2])
        .join(&digest[2..4])
        .join(digest)
}

fn stage_object(root: &Path, digest: &str, bytes: &[u8]) {
    assert_eq!(sha256(bytes), digest);
    let path = object_path(root, digest);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn stage_metadata(root: &Path, publication: &PreparedPublication) {
    for (digest, bytes) in &publication.objects {
        stage_object(root, digest, bytes);
    }
}

fn read_project(root: &Path) -> (Manifest, u64) {
    read_publication(
        &fs::read(root.join("manifest.json")).unwrap(),
        |digest, _| {
            fs::read(object_path(root, digest))
                .map_err(|error| Error::new("blob_missing", error.to_string()))
        },
    )
    .unwrap()
}

fn call(service: &Service, command: Command, request: Value) -> Value {
    service
        .execute(command, request)
        .unwrap_or_else(|error| panic!("{}: {error}", command.name()))
}

#[test]
fn portable_catalog_preserves_oriented_source_and_saved_selection_for_native_replay() {
    let service = Service::one_shot();
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("portable.quanta");
    let original = temp.path().join("original.jpg");
    fs::write(&original, SOURCE).unwrap();

    let portable = portable::create_project("1".repeat(64), SOURCE, None, None).unwrap();
    let initial = prepare_publication(&portable, 1).unwrap();
    assert_eq!(
        initial.blobs[&portable.source.identity.digest],
        SOURCE.len() as u64
    );
    stage_object(&project, &portable.source.identity.digest, SOURCE);
    stage_metadata(&project, &initial);
    let root = project.join("manifest.json");
    fs::write(&root, &initial.root).unwrap();

    let opened = call(&service, Command::Open, json!({"document": project}));
    let from_native = call(
        &service,
        Command::Open,
        json!({
            "document": temp.path().join("native.quanta"), "source": original
        }),
    );
    for field in ["head", "source", "revision"] {
        assert_eq!(opened[field], from_native[field], "{field}");
    }
    let head = opened["head"].as_str().unwrap();
    let rendered = call(
        &service,
        Command::Render,
        json!({
            "document": project, "revision": head, "targets": ["receipt"]
        }),
    );
    let frame = &rendered["frame"];
    assert_eq!(json!([frame["width"], frame["height"]]), json!([32, 48]));
    let request = json!({
        "document": project, "revision": head, "frame": frame["id"],
        "idempotency_key": "chart-foreground", "model": "cpu-point-v2",
        "positive_points": [[8, 8]], "negative_points": [[24, 8]]
    });
    let selection = call(&service, Command::Segment, request.clone());
    assert_eq!(call(&service, Command::Segment, request), selection);
    let coverage = selection["metadata"]["raster_digest"].as_str().unwrap();
    let mask = selection["mask_ids"][0].as_str().unwrap();

    let (mut manifest, generation) = read_project(&project);
    let existing = prepare_publication(&manifest, generation).unwrap();
    assert_eq!(existing.root, fs::read(&root).unwrap());
    for (digest, bytes) in existing.objects {
        assert_eq!(bytes, fs::read(object_path(&project, &digest)).unwrap());
    }
    assert_eq!(existing.blobs[coverage], 32 * 48);
    assert!(manifest.inferences.contains_key("chart-foreground"));

    let apply = json!({
        "document": project, "base_revision": head, "edits": [{
            "action": "insert", "node": {
                "id": "foreground", "type": "exposure", "version": 1,
                "params": {"ev": -1}, "mask": mask
            }
        }]
    });
    let candidate = portable::apply(
        &mut manifest,
        portable::parse_request(apply.clone()).unwrap(),
    )
    .unwrap();
    let revision = &candidate.revision.id;
    assert_eq!(manifest.head, head);
    assert_eq!(
        call(&service, Command::Apply, apply)["revision"]["id"],
        *revision
    );

    let (before_save, generation) = read_project(&project);
    assert_eq!(before_save, manifest);
    let save = json!({"document": project, "revision": revision, "expected_head": head});
    let save_request = portable::parse_request(save).unwrap();
    portable::save(&mut manifest, save_request).unwrap();
    let stale = portable::parse_request(json!({
        "document": project, "revision": head, "expected_head": head
    }))
    .unwrap();
    let error = portable::save(&mut manifest, stale).unwrap_err();
    assert_eq!(error.code, "head_conflict");
    assert_eq!(manifest.head, *revision);

    let saved = prepare_publication(&manifest, generation + 1).unwrap();
    stage_metadata(&project, &saved);
    assert_eq!(read_project(&project), (before_save, generation));
    fs::write(&root, &saved.root).unwrap();
    assert_eq!(read_project(&project), (manifest, generation + 1));

    let copy = temp.path().join("reopened.quanta");
    for (digest, length) in &saved.blobs {
        let bytes = fs::read(object_path(&project, digest)).unwrap();
        assert_eq!(bytes.len() as u64, *length);
        stage_object(&copy, digest, &bytes);
    }
    stage_metadata(&copy, &saved);
    fs::write(copy.join("manifest.json"), saved.root).unwrap();
    assert_eq!(
        call(&service, Command::Verify, json!({"document": copy}))["source_verified"],
        true
    );
    assert_eq!(
        call(&service, Command::Open, json!({"document": copy}))["head"],
        *revision
    );
    let destination = temp.path().join("developed.png");
    let exported = call(
        &service,
        Command::Export,
        json!({
            "document": copy, "revision": revision, "destination": destination, "format": "png"
        }),
    );
    assert_eq!(
        json!([exported["width"], exported["height"]]),
        json!([32, 48])
    );
    assert_ne!(exported["pixel_digest"], rendered["pixel_digest"]);
    assert!(
        fs::read(destination)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
}

#[test]
fn portable_reads_reject_metadata_with_changed_bytes() {
    let project = portable::create_project("2".repeat(64), SOURCE, None, None).unwrap();
    let publication = prepare_publication(&project, 1).unwrap();
    let error = read_publication(&publication.root, |digest, _| {
        let mut bytes = publication.objects[digest].clone();
        bytes.push(b' ');
        Ok(bytes)
    })
    .unwrap_err();
    assert_eq!(error.code, "blob_digest_mismatch");
}

#[test]
fn adaptive_grade_snapshot_replays_without_a_model_and_rejects_changed_lut() {
    use quanta_core::ADAPTIVE_GRADE_LUT_BYTES;
    use quanta_service::grade::{self, GradeRequest};

    let service = Service::one_shot();
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("graded.quanta");
    let initial = portable::create_project("3".repeat(64), SOURCE, None, None).unwrap();
    stage_object(&project, &initial.source.identity.digest, SOURCE);
    let before = prepare_publication(&initial, 1).unwrap();
    stage_metadata(&project, &before);
    let root = project.join("manifest.json");
    fs::write(&root, &before.root).unwrap();
    let rendered = call(
        &service,
        Command::Render,
        json!({
            "document": project, "revision": initial.head, "width": 256, "height": 256,
            "targets": ["receipt"],
        }),
    );
    let frame = serde_json::from_value(rendered["frame"].clone()).unwrap();
    let request = GradeRequest {
        document: project.clone(),
        revision: initial.head.clone(),
        id: "grade".into(),
        strength: 1.0,
        mask: None,
        idempotency_key: Some("repeatable-grade".into()),
    };
    let lut = vec![0; ADAPTIVE_GRADE_LUT_BYTES];
    let (mut manifest, generation) = read_project(&project);
    let result = grade::publish(
        &mut manifest,
        &request,
        &frame,
        "2".repeat(64),
        lut.clone(),
        "test".into(),
    )
    .unwrap();
    let repeat = grade::existing_result(&manifest, &request)
        .unwrap()
        .unwrap();
    assert_eq!(repeat.revision, result.revision);
    assert_eq!(manifest.head, initial.head);
    let mut changed = request.clone();
    changed.strength = 0.5;
    assert_eq!(
        grade::existing_result(&manifest, &changed)
            .unwrap_err()
            .code,
        "idempotency_conflict"
    );

    let grade = &result.revision.id;
    let digest = &result.inference.lut_sha256;
    assert!(result.revision.recipe.dependencies.contains(digest));
    manifest.save(grade, &initial.head).unwrap();
    let published = prepare_publication(&manifest, generation + 1).unwrap();
    assert_eq!(published.objects[digest], lut);
    stage_metadata(&project, &published);
    fs::write(&root, &published.root).unwrap();
    let copy = temp.path().join("backup.quanta");
    call(
        &service,
        Command::Backup,
        json!({"document": project, "destination": copy}),
    );
    assert_eq!(fs::read(object_path(&copy, digest)).unwrap(), lut);
    assert!(read_project(&copy).0.grade_lut(digest).is_some());
    let export_path = temp.path().join("graded.png");
    let exported = call(
        &service,
        Command::Export,
        json!({"document": copy, "revision": grade, "destination": export_path, "format": "png"}),
    );
    assert_ne!(exported["pixel_digest"], rendered["pixel_digest"]);
    let lifted = call(
        &service,
        Command::Apply,
        json!({"document": copy, "base_revision": grade, "edits":[
            {"action":"set", "node_id":"grade", "params":{"strength":0.0}}
        ]}),
    );
    let replayed = call(
        &service,
        Command::Render,
        json!({"document": copy, "revision": lifted["revision"]["id"], "width": 256,
               "height": 256, "targets": ["receipt"]}),
    );
    assert_eq!(replayed["pixel_digest"], rendered["pixel_digest"]);

    let mut corrupt = lut;
    corrupt[0] = 1;
    fs::write(object_path(&copy, digest), corrupt).unwrap();
    let error = service
        .execute(Command::Verify, json!({"document": copy}))
        .unwrap_err();
    assert_eq!(error.code, "blob_digest_mismatch");
}

#[test]
fn retained_repair_replays_on_the_oriented_grid_and_rejects_stale_inputs() {
    use quanta_core::{Frame, Rect, RepairPatch, repair_input_key};
    use quanta_render::{OutputProfile, RenderSpec};
    use quanta_service::repair_candidate::{RepairProvenance, RepairRequest, publish};

    let service = Service::one_shot();
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("prepared.quanta");
    let original = temp.path().join("original.jpg");
    fs::write(&original, SOURCE).unwrap();
    let opened = call(
        &service,
        Command::Open,
        json!({"document": project, "source": original}),
    );
    let head = opened["head"].as_str().unwrap();
    let render = |document: &Path, revision: &str| {
        call(
            &service,
            Command::Render,
            json!({"document": document, "revision": revision,
            "profile": "working", "targets": ["pixels"]}),
        )
    };
    let baseline = render(&project, head);
    let frame: Frame = serde_json::from_value(baseline["frame"].clone()).unwrap();
    let [a, b, c, d, e, f] = frame.source_to_frame.unwrap();
    let region = Rect {
        x: 2,
        y: 4,
        width: 2,
        height: 1,
    };
    let projection = |x: u32, y: u32| {
        let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        (
            (a * x + b * y + c).floor() as u32,
            (d * x + e * y + f).floor() as u32,
        )
    };
    let (first_x, first_y) = projection(region.x, region.y);
    let mask = call(
        &service,
        Command::Mask,
        json!({"document": project, "frame":frame.id, "geometry": {
            "type":"rectangle", "x":first_x,"y":first_y,"width":1,"height":1
        }}),
    );
    let (mut manifest, generation) = read_project(&project);
    let input = repair_input_key(&manifest.revision(head).unwrap().recipe, None).unwrap();
    let patch = RepairPatch::encode(
        region,
        &input,
        [([1.0, 0.125, 0.5], 1.0), ([1.0, 0.0, 1.0], 0.0)],
    )
    .unwrap();
    let request = RepairRequest {
        revision: head.to_owned(),
        mask: mask["mask"]["id"].as_str().unwrap().into(),
        id: "retained".into(),
        strength: 1.0,
        idempotency_key: Some("test-repair".into()),
    };
    let provenance = RepairProvenance {
        model: "independent-vector".into(),
        graph_sha256: "a".repeat(64),
        runtime: "fixture".into(),
        preprocessing: "source-grid-v1".into(),
        model_input_sha256: "b".repeat(64),
    };
    let spec = RenderSpec {
        profile: OutputProfile::Working,
        ..RenderSpec::default()
    };
    let candidate = publish(
        &mut manifest,
        &request,
        &frame,
        &spec,
        patch.clone(),
        provenance.clone(),
    )
    .unwrap();
    assert_eq!(manifest.head, head);
    assert_eq!(
        publish(
            &mut manifest,
            &request,
            &frame,
            &spec,
            Vec::new(),
            provenance
        )
        .unwrap()
        .revision
        .id,
        candidate.revision.id
    );
    let publication = prepare_publication(&manifest, generation + 1).unwrap();
    assert_eq!(publication.objects[&candidate.receipt.patch_sha256], patch);
    stage_metadata(&project, &publication);
    fs::write(project.join("manifest.json"), &publication.root).unwrap();
    let candidate_id = candidate.revision.id.as_str();
    call(
        &service,
        Command::Save,
        json!({"document": project, "expected_head": head, "revision": candidate_id}),
    );
    let backup = temp.path().join("backup.quanta");
    call(
        &service,
        Command::Backup,
        json!({"document": project, "destination": backup}),
    );
    assert_eq!(
        fs::read(object_path(&backup, &candidate.receipt.patch_sha256)).unwrap(),
        patch
    );
    let replay = render(&backup, candidate_id);
    let old_pixels = fs::read(baseline["pixels"]["path"].as_str().unwrap()).unwrap();
    let new_pixels = fs::read(replay["pixels"]["path"].as_str().unwrap()).unwrap();
    let center = (first_y * frame.width + first_x) as usize * 16;
    assert_eq!(&new_pixels[..center], &old_pixels[..center]);
    assert_eq!(&new_pixels[center + 12..], &old_pixels[center + 12..]);
    assert_eq!(
        &new_pixels[center..center + 12],
        &[1.0_f32, 0.125, 0.5]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>()
    );
    let stale = service.execute(Command::Apply, json!({"document": backup, "base_revision": candidate_id, "edits": [
        { "action":"insert", "node": {"id":"earlier", "type":"exposure", "version":1, "params":{"ev":1} } }
    ]})).unwrap_err();
    assert_eq!(stale.code, "stale_repair_patch");
    let zero = call(
        &service,
        Command::Apply,
        json!({"document":backup,"base_revision":candidate_id,"edits":[
            {"action":"set", "node_id":"retained", "params":{"strength":0.0}}
        ]}),
    );
    assert_eq!(
        render(&backup, zero["revision"]["id"].as_str().unwrap())["pixel_digest"],
        baseline["pixel_digest"]
    );
    if let Some(destination) = std::env::var_os("QUANTA_TEST_REPAIR_PROJECT") {
        call(
            &service,
            Command::Backup,
            json!({"document": project, "destination": PathBuf::from(destination)}),
        );
    }
    let patch_path = object_path(&backup, &candidate.receipt.patch_sha256);
    let mut corrupt = patch;
    corrupt[0] ^= 1;
    fs::write(patch_path, corrupt).unwrap();
    assert!(
        service
            .execute(Command::Verify, json!({"document": backup}))
            .is_err()
    );
}
