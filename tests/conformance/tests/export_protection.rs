mod common;

use std::{fs, path::Path};

use quanta_service::{Command, Service};
use serde_json::json;

#[tokio::test]
async fn cli_exports_a_region_of_a_grid_above_the_old_pixel_limit() {
    let scratch = tempfile::tempdir().unwrap();
    let document = scratch.path().join("large-grid.quanta");
    let destination = scratch.path().join("region.png");
    let transport = common::Transport::Cli;
    let environment = common::ProcessEnvironment {
        values: vec![("QUANTA_WORKING_MEMORY_BYTES", "1".into())],
        ..Default::default()
    };
    let opened = common::open_chart(transport, &document, &environment).await;
    let mut request = json!({
        "document": document, "revision": opened["head"], "targets": ["receipt"],
        "width": 8001, "height": 8000,
        "region": {"x": 7997, "y": 7996, "width": 4, "height": 4},
    });
    let rendered = transport
        .call(Command::Render, request.clone(), &environment)
        .await
        .success();
    request.as_object_mut().unwrap().remove("targets");
    request["destination"] = json!(destination);
    let exported = transport
        .call(Command::Export, request, &environment)
        .await
        .success();
    assert_eq!(exported["frame"], rendered["frame"]);
    assert_eq!(exported["frame"]["full_width"], 8001);
    assert_eq!(exported["frame"]["full_height"], 8000);
    assert_eq!(image::image_dimensions(destination).unwrap(), (4, 4));
}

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
    let mut destinations = vec![manifest.clone(), doc.join("objects/forbidden-destination")];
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

#[test]
fn embedded_import_protects_the_original_and_its_aliases() {
    let scratch = tempfile::tempdir().unwrap();
    let document = scratch.path().join("embedded.quanta");
    let source = scratch.path().join("original.png");
    fs::copy(common::fixture("raster/asymmetric-rgba.png"), &source).unwrap();
    let original = fs::read(&source).unwrap();
    let service = Service::new();
    let opened = service
        .execute(Command::Open, json!({"document":document,"source":source}))
        .unwrap();
    let hardlink = scratch.path().join("hardlink.png");
    fs::hard_link(&source, &hardlink).unwrap();
    let mut destinations = vec![source.clone(), hardlink];
    #[cfg(unix)]
    {
        let alias = scratch.path().join("symlink.png");
        std::os::unix::fs::symlink(&source, &alias).unwrap();
        destinations.push(alias);
    }
    for destination in destinations {
        let error = service.execute(Command::Export, json!({
            "document":document,"revision":opened["head"],"destination":destination,"replace":true
        })).unwrap_err();
        assert_eq!(error.code, "source_overwrite", "{}", destination.display());
        assert_eq!(fs::read(destination).unwrap(), original);
    }
}

#[tokio::test]
async fn directory_suffixes_do_not_retarget_an_export_to_a_file() {
    let scratch = tempfile::tempdir().unwrap();
    let document = scratch.path().join("chart.quanta");
    let destination = scratch.path().join("delivery.png");
    let original = b"earlier delivery";
    fs::write(&destination, original).unwrap();

    let config = common::ProcessEnvironment::default();
    let opened = common::open_chart(common::Transport::Cli, &document, &config).await;
    for transport in [common::Transport::Cli, common::Transport::Mcp] {
        for suffix in ["/", "/.", "/./"] {
            let request = json!({
                "document":document, "revision":opened["head"], "replace":true,
                "destination":format!("{}{suffix}",destination.display())
            });
            let reply = transport.call(Command::Export, request, &config).await;
            assert_eq!(fs::read(&destination).unwrap(), original, "suffix {suffix}");
            assert!(reply.error);
            assert_eq!(reply.body["error"]["code"], "invalid_destination");
            assert_eq!(reply.body["error"]["field"], "destination");
        }
    }
}
