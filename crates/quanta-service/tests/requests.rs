use quanta_service::{Command, ExportRequest, RenderRequest, Service};
use serde_json::json;

#[test]
fn flat_commands_reject_unknown_fields() {
    for command in [
        Command::Render,
        Command::Measure,
        Command::Compare,
        Command::Export,
    ] {
        let error = Service::new()
            .execute(command, json!({"document": "unused", "revison": "typo"}))
            .unwrap_err();
        assert_eq!(error.code, "invalid_request");
        assert_eq!(error.field.as_deref(), Some("revison"));
        assert_eq!(command.input_schema()["additionalProperties"], false);
    }
}

#[test]
fn export_distinguishes_render_quality_and_jpeg_quality() {
    let input = json!({
        "document": "document",
        "revision": "revision",
        "destination": "delivery.jpeg",
        "format": "jpeg",
        "jpeg_quality": 75,
        "quality": "exact",
        "long_edge": 512,
        "replace": true
    });
    let schema = Command::Export.input_schema();
    for key in input.as_object().unwrap().keys() {
        assert!(schema["properties"].get(key).is_some(), "{key}");
    }
    let request: ExportRequest = serde_json::from_value(input).unwrap();
    assert_eq!(request.settings.long_edge, Some(512));
    assert_eq!(request.encoding.quality, 75);
    assert!(request.encoding.replace);
    let values = serde_json::to_value(request).unwrap();
    assert_eq!(values["quality"], "exact");
    assert_eq!(values["jpeg_quality"], 75);

    let default_render: RenderRequest =
        serde_json::from_value(json!({"document": "document", "revision": "revision"})).unwrap();
    assert_eq!(
        serde_json::to_value(default_render).unwrap()["quality"],
        "exact"
    );
}

#[test]
fn disposable_artifact_paths_cannot_host_the_source() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("document");
    let cache = document.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let source = cache.join("original.png");
    let original = quanta_io::encode(1, 1, &[[0.1, 0.2, 0.3, 1.0]], &Default::default()).unwrap();
    std::fs::write(&source, &original).unwrap();

    let error = Service::new()
        .execute(
            Command::Open,
            json!({"document": document, "source": source}),
        )
        .unwrap_err();
    assert_eq!(error.code, "invalid_source");
    assert_eq!(error.field.as_deref(), Some("source"));
    assert_eq!(std::fs::read(&source).unwrap(), original);
    assert!(!document.join("manifest.json").exists());
}
