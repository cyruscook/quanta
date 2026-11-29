use std::fs;
use std::path::Path;

use quanta_core::{Error, RENDERER_VERSION, sha256};
use quanta_store::Store;
use serde_json::Value;

#[test]
fn historical_migration_preserves_head_and_assets_on_failure() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let history = fixtures.join("historical/v0.0.1");
    let cases: Value =
        serde_json::from_slice(&fs::read(history.join("cases.json")).unwrap()).unwrap();
    let case = &cases["expected"];
    let archive = history.join(cases["document"].as_str().unwrap());
    let archived_manifest = fs::read(archive.join("manifest.json")).unwrap();
    assert_eq!(sha256(&archived_manifest), cases["document_sha256"]);
    let temporary = tempfile::tempdir().unwrap();
    let document = temporary.path().join("portrait.quanta");
    fs::create_dir_all(document.join("blobs")).unwrap();
    let manifest_path = document.join("manifest.json");
    let mut manifest: Value = serde_json::from_slice(&archived_manifest).unwrap();
    manifest["version"] = quanta_store::MANIFEST_VERSION.into();
    manifest["project_id"] = "a".repeat(64).into();
    manifest["source"]
        .as_object_mut()
        .unwrap()
        .remove("locator");
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let source_digest = manifest["source"]["identity"]["digest"].as_str().unwrap();
    let source = fixtures.join(cases["source"].as_str().unwrap());
    fs::copy(source, document.join("blobs").join(source_digest)).unwrap();
    let blob_digest = case["mask_digest"].as_str().unwrap();
    let blob_path = document.join("blobs").join(blob_digest);
    let blob = fs::read(archive.join("blobs").join(blob_digest)).unwrap();
    fs::write(&blob_path, &blob).unwrap();

    let store = Store::open(&document).unwrap();
    let before = store.read().unwrap();
    assert_eq!(before.head, case["head"]);
    assert_eq!(
        before
            .revision(&before.head)
            .unwrap()
            .recipe
            .renderer_version,
        "0.0.1"
    );
    assert_eq!(
        before
            .revision(case["branch"].as_str().unwrap())
            .unwrap()
            .parent,
        before.revision(&before.head).unwrap().parent
    );
    let before_bytes = fs::read(&manifest_path).unwrap();

    fs::remove_file(&blob_path).unwrap();
    let missing = store.migrate(&before.head).unwrap_err();
    assert_eq!(missing.code, "blob_missing");
    assert_eq!(missing.details["digest"], blob_digest);
    assert_eq!(missing.details["mask"], case["mask_id"]);
    assert_eq!(fs::read(&manifest_path).unwrap(), before_bytes);

    fs::write(&blob_path, b"corrupted raster").unwrap();
    let corrupt = store.migrate(&before.head).unwrap_err();
    assert_eq!(corrupt.code, "blob_digest_mismatch");
    assert_eq!(corrupt.details["digest"], blob_digest);
    assert_eq!(fs::read(&manifest_path).unwrap(), before_bytes);
    fs::write(&blob_path, &blob).unwrap();

    let failed = store
        .with_migration(&before.head, |pending, candidate| {
            assert_eq!(pending.revision(&candidate.id)?, candidate);
            assert_eq!(candidate.recipe.renderer_version, RENDERER_VERSION);
            assert_eq!(pending.head, before.head);
            assert_eq!(store.read()?, before);
            Err::<(), _>(Error::new(
                "test_failed_report",
                "Migration report interrupted",
            ))
        })
        .unwrap_err();
    assert_eq!(failed.code, "test_failed_report");
    assert_eq!(fs::read(&manifest_path).unwrap(), before_bytes);
    assert_eq!(store.read_blob(blob_digest).unwrap(), blob);

    let migrated = store.migrate(&before.head).unwrap();
    let after = store.read().unwrap();
    assert_eq!(after.head, before.head);
    assert_eq!(after.masks, before.masks);
    assert_eq!(after.inferences, before.inferences);
    assert_eq!(migrated.parent.as_deref(), Some(before.head.as_str()));
    assert!(
        before
            .revisions
            .iter()
            .all(|(id, revision)| after.revision(id).unwrap() == revision)
    );
    assert_eq!(after.revisions.len(), before.revisions.len() + 1);
}
