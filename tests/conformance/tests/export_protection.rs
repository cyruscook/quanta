use std::{fs, path::Path};

use quanta_service::{Command, Service};
use serde_json::json;

#[test]
fn export_replacement_preserves_internal_document_files() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = tmp.path().join("example");
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/raster/asymmetric-rgba.png");
    let service = Service::new();
    let open = service
        .execute(Command::Open, json!({"source":source,"document":doc}))
        .unwrap();
    let manifest = doc.join("manifest.json");
    let initial = fs::read(&manifest).unwrap();
    let mut destinations = vec![manifest.clone(), doc.join("blobs/forbidden-destination")];
    #[cfg(unix)]
    {
        let alias = tmp.path().join("alias");
        std::os::unix::fs::symlink(&doc, &alias).unwrap();
        destinations.push(alias.join("manifest.json"));
    }
    for destination in destinations {
        let result = service.execute(
            Command::Export,
            json!({
                "document":doc,"revision":open["head"],"destination":destination,"replace":true
            }),
        );
        assert!(result.is_err(), "export replaced {}", destination.display());
        assert_eq!(fs::read(&manifest).unwrap(), initial);
    }
    let reopened = service
        .execute(Command::Open, json!({"document":doc}))
        .unwrap();
    assert_eq!(reopened["head"], open["head"]);
}
