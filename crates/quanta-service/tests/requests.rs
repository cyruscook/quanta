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
fn explain_reports_dehaze_light_on_request() {
    let temporary = tempfile::tempdir().unwrap();
    let document = temporary.path().join("atmosphere.quanta");
    let source = temporary.path().join("source.png");
    let original =
        quanta_io::encode(3, 2, &[[0.5, 0.6, 0.7, 1.0]; 6], &Default::default()).unwrap();
    std::fs::write(&source, original).unwrap();
    let service = Service::new();
    let opened = service
        .execute(
            Command::Open,
            json!({"document": document, "source": source}),
        )
        .unwrap();
    let applied = service.execute(Command::Apply, json!({
        "document": document, "base_revision": opened["head"],
        "edits": [{"action": "insert", "node": {
            "id": "air", "type": "dehaze", "version": 1, "params": {"atmospheric_light": [0.5, 0.6, 0.7]}
        }}]
    })).unwrap();
    let mut request =
        json!({"document": document, "revision": applied["revision"]["id"], "long_edge": 2});
    let explained = service.execute(Command::Explain, request.clone()).unwrap();
    assert!(explained.get("dehaze").is_none());
    request["dehaze_node"] = json!("air");
    let explained = service.execute(Command::Explain, request.clone()).unwrap();
    assert_eq!(
        explained["dehaze"],
        json!({
            "node_id": "air", "method": "override", "atmospheric_light": [0.5, 0.6, 0.7]
        })
    );
    request["dehaze_node"] = json!("missing");
    let error = service.execute(Command::Explain, request).unwrap_err();
    assert_eq!(error.field.as_deref(), Some("dehaze_node"));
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
