mod common;

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use common::{ProcessEnvironment, Transport, fixture, sha256};
use quanta_core::RENDERER_VERSION;
use quanta_service::Command;
use serde_json::{Value, json};

const INSTALL: &str = "QUANTA_RENDERER_0_0_1";

fn copy_archive(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for item in fs::read_dir(source).unwrap() {
        let item = item.unwrap();
        let target = destination.join(item.file_name());
        if item.file_type().unwrap().is_dir() {
            copy_archive(&item.path(), &target);
        } else {
            fs::copy(item.path(), target).unwrap();
        }
    }
}

struct Historical {
    reference: Value,
    document: PathBuf,
    source: PathBuf,
    _directory: tempfile::TempDir,
}

impl Historical {
    fn new(recording: &str) -> Self {
        let fixtures = fixture(&format!("historical/{recording}"));
        let reference: Value =
            serde_json::from_slice(&fs::read(fixtures.join("cases.json")).unwrap()).unwrap();
        let archive = fixtures.join(reference["document"].as_str().unwrap());
        assert_eq!(
            sha256(&fs::read(archive.join("manifest.json")).unwrap()),
            reference["document_sha256"]
        );
        let original = fixture(reference["source"].as_str().unwrap());
        assert_eq!(
            sha256(&fs::read(&original).unwrap()),
            reference["source_sha256"]
        );

        let directory = tempfile::tempdir().unwrap();
        let document = directory.path().join("archived.quanta");
        let source = directory.path().join("moved-portrait.dng");
        copy_archive(&archive, &document);
        fs::copy(original, &source).unwrap();
        Self {
            reference,
            document,
            source,
            _directory: directory,
        }
    }

    async fn relink(&self, config: &ProcessEnvironment) {
        let expected = &self.reference["expected"];
        let missing_locator = json!({"document": self.document});
        let archived = fs::read(self.document.join("manifest.json")).unwrap();
        for transport in [Transport::Cli, Transport::Mcp] {
            let missing = transport
                .call(Command::Open, missing_locator.clone(), config)
                .await;
            assert!(missing.error);
            assert_eq!(
                missing.body["error"]["code"],
                expected["moved_source_error"]
            );
        }

        let wrong = self.source.with_file_name("different.dng");
        fs::write(&wrong, b"different source bytes").unwrap();
        let mismatched = Transport::Mcp
            .call(
                Command::Open,
                json!({
                    "document": self.document, "source": wrong, "relink": true
                }),
                config,
            )
            .await;
        assert!(mismatched.error);
        assert_eq!(mismatched.body["error"]["code"], "source_digest_mismatch");
        assert_eq!(
            fs::read(self.document.join("manifest.json")).unwrap(),
            archived
        );

        let relinked = Transport::Cli
            .call(
                Command::Open,
                json!({
                    "document": self.document, "source": self.source, "relink": true
                }),
                config,
            )
            .await
            .success();
        assert_eq!(relinked["head"], expected["head"]);
        assert_eq!(
            relinked["source"]["locator"],
            self.source.canonicalize().unwrap().to_str().unwrap()
        );
    }

    async fn describe(&self, config: &ProcessEnvironment) -> Value {
        let request = json!({"document": self.document});
        let described = Transport::Cli
            .call(Command::Describe, request.clone(), config)
            .await
            .success();
        let mcp = Transport::Mcp
            .call(Command::Describe, request, config)
            .await
            .success();
        assert_eq!(described, mcp);
        let expected = &self.reference["expected"];
        assert_eq!(described["head"], expected["head"]);
        assert_eq!(
            described["renderer_version"],
            self.reference["renderer_version"]
        );
        assert_eq!(
            described["revision"]["recipe_digest"],
            expected["recipe_digest"]
        );
        let branch = expected["branch"].as_str().unwrap();
        assert_eq!(
            described["revisions"][branch]["parent"],
            expected["intermediate"]
        );
        let mask_id = expected["mask_id"].as_str().unwrap();
        assert_eq!(
            described["masks"][mask_id]["kind"]["digest"],
            expected["mask_digest"]
        );
        described
    }
}

#[tokio::test]
async fn archived_document_exposes_dependencies_when_renderer_is_missing() {
    let archived = Historical::new("v0.0.1");
    let config = ProcessEnvironment {
        clear_worker_env: true,
        unset: vec![INSTALL],
        values: vec![("QUANTA_DISABLE_INFERENCE", "1".into())],
    };
    let moved = archived.describe(&config).await;
    assert_eq!(
        moved["source"]["locator"],
        archived.reference["original_locator"]
    );
    archived.relink(&config).await;
    let described = archived.describe(&config).await;
    assert_eq!(described["renderer_available"], false);
    assert!(described.get("resolved_plan").is_none());
    let discovered = Transport::Cli
        .call(
            Command::Discover,
            json!({"document": archived.document}),
            &config,
        )
        .await
        .success();
    assert_eq!(discovered["renderer_version"], "0.0.1");
    assert_eq!(discovered["recipes"], json!([]));

    let expected = &archived.reference["expected"];
    let request = json!({"document": archived.document, "revision": expected["head"]});
    let cli = Transport::Cli
        .call(Command::Render, request.clone(), &config)
        .await;
    let mcp = Transport::Mcp.call(Command::Render, request, &config).await;
    assert_eq!(cli, mcp);
    assert!(cli.error);
    assert_eq!(
        cli.body["error"]["code"],
        expected["missing_renderer_error"]
    );
    assert_eq!(cli.body["error"]["field"], "renderer_version");
    assert_eq!(
        cli.body["error"]["details"]["required_renderer_version"],
        "0.0.1"
    );
    let before = fs::read(archived.document.join("manifest.json")).unwrap();
    let request = json!({"document": archived.document, "base_revision": expected["head"]});
    let cli = Transport::Cli
        .call(Command::Migrate, request.clone(), &config)
        .await;
    let mcp = Transport::Mcp
        .call(Command::Migrate, request, &config)
        .await;
    assert_eq!(cli, mcp);
    assert!(cli.error);
    assert_eq!(
        cli.body["error"]["code"],
        expected["missing_renderer_error"]
    );
    assert_eq!(
        fs::read(archived.document.join("manifest.json")).unwrap(),
        before
    );

    assert_eq!(archived.describe(&config).await["head"], expected["head"]);
}

#[tokio::test]
async fn installed_historical_renderer_replays_and_migrates_across_transports() {
    let Some(renderer) = env::var_os(INSTALL) else {
        assert_ne!(
            env::var("QUANTA_RELEASE_ACCEPTANCE").as_deref(),
            Ok("1"),
            "release qualification must supply the verified v0.0.1 renderer"
        );
        eprintln!(
            "Historical renderer is unconfigured. The separate unavailability case still runs."
        );
        return;
    };
    let config = ProcessEnvironment {
        clear_worker_env: true,
        unset: Vec::new(),
        values: vec![
            (INSTALL, renderer),
            ("QUANTA_DISABLE_INFERENCE", "1".into()),
        ],
    };
    replay_and_migrate(Historical::new("v0.0.1"), &config).await;
}

#[tokio::test]
async fn embedded_historical_renderer_replays_release_and_prior_main_across_transports() {
    let config = ProcessEnvironment {
        clear_worker_env: true,
        unset: vec![INSTALL],
        values: vec![("QUANTA_DISABLE_INFERENCE", "1".into())],
    };
    for recording in ["v1.0.1", "main-e6830b0"] {
        replay_and_migrate(Historical::new(recording), &config).await;
    }
}

async fn replay_and_migrate(archived: Historical, config: &ProcessEnvironment) {
    archived.relink(config).await;
    let described = archived.describe(config).await;
    assert_eq!(described["renderer_available"], true);
    assert!(
        described["operations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|operation| !matches!(
                operation["type"].as_str(),
                Some("rgb_matrix" | "hue_grade" | "luminance_curve")
            ))
    );

    let expected = &archived.reference["expected"];
    let historical_version = &archived.reference["renderer_version"];
    if historical_version == quanta_core::LEGACY_RENDERER_VERSION {
        assert_eq!(
            described["resolved_plan"]["renderer_version"],
            *historical_version
        );
        let discovery = Transport::Cli
            .call(
                Command::Discover,
                json!({"document": archived.document}),
                config,
            )
            .await
            .success();
        assert_eq!(discovery["renderer_version"], *historical_version);
        assert_eq!(discovery["recipes"], json!([]));
    }
    let edit = json!({
        "document": archived.document, "base_revision": expected["head"],
        "edits": [{"action": "set", "node_id": "face_light", "params": {"ev": 0.5}}]
    });
    let blocked = Transport::Cli
        .call(Command::Apply, edit.clone(), config)
        .await;
    let mcp_blocked = Transport::Mcp.call(Command::Apply, edit, config).await;
    assert_eq!(blocked, mcp_blocked);
    assert!(blocked.error);
    assert_eq!(blocked.body["error"]["code"], "migration_required");

    for (name, revision, region) in [
        ("pixel_digest", &expected["head"], Value::Null),
        (
            "region_pixel_digest",
            &expected["head"],
            archived.reference["exact_region"].clone(),
        ),
        ("branch_pixel_digest", &expected["branch"], Value::Null),
    ] {
        let request = json!({
            "document": archived.document, "revision": revision, "quality": "exact", "region": region
        });
        let cli = Transport::Cli
            .call(Command::Render, request.clone(), config)
            .await
            .success();
        let mcp = Transport::Mcp
            .call(Command::Render, request, config)
            .await
            .success();
        assert_eq!(cli, mcp);
        assert_eq!(cli["settings"]["renderer_version"], *historical_version);
        assert_eq!(cli["pixel_digest"], expected[name]);
        let pixels = fs::read(cli["pixels"]["path"].as_str().unwrap()).unwrap();
        assert_eq!(sha256(&pixels), expected[name]);
    }

    let measure = json!({
        "document": archived.document, "revision": expected["head"],
        "measurement": {"stage": "output", "point": [107.5, 82.5]}
    });
    let measured = Transport::Cli
        .call(Command::Measure, measure.clone(), config)
        .await
        .success();
    let measured_mcp = Transport::Mcp
        .call(Command::Measure, measure, config)
        .await
        .success();
    assert_eq!(measured, measured_mcp);
    assert_eq!(
        measured["settings"]["renderer_version"],
        *historical_version
    );
    assert_eq!(measured["measurement"]["sample_count"], 1);
    assert_eq!(
        measured["measurement"]["channels"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    let destination = archived.source.with_file_name("delivered.png");
    let export = json!({
        "document": archived.document, "revision": expected["head"], "destination": destination,
        "format": "png", "replace": true
    });
    let exported = Transport::Cli
        .call(Command::Export, export.clone(), config)
        .await
        .success();
    let exported_mcp = Transport::Mcp
        .call(Command::Export, export, config)
        .await
        .success();
    assert_eq!(exported, exported_mcp);
    assert_eq!(
        exported["settings"]["renderer_version"],
        *historical_version
    );
    assert_eq!(exported["pixel_digest"], expected["pixel_digest"]);
    assert_eq!(exported["digest"], sha256(&fs::read(&destination).unwrap()));
    assert_eq!(image::image_dimensions(destination).unwrap(), (256, 320));

    if historical_version == quanta_core::LEGACY_RENDERER_VERSION {
        let destination = archived.source.with_file_name("historical-linear.tiff");
        let exported = Transport::Cli
            .call(
                Command::Export,
                json!({
                    "document": archived.document, "revision": expected["head"],
                    "destination": destination, "format": "tiff",
                    "bit_depth": 16, "profile": "linear_srgb",
                }),
                config,
            )
            .await
            .success();
        assert_eq!(exported["profile"], "scene-linear-srgb-v1");
        assert_eq!(exported["encoder_version"], "tiff-0.11.3/rgb-strip-v1");
        assert_eq!(exported["digest"], sha256(&fs::read(&destination).unwrap()));
    }

    let request = json!({"document": archived.document, "base_revision": expected["head"]});
    let migrated = Transport::Cli
        .call(Command::Migrate, request.clone(), config)
        .await
        .success();
    let migrated_again = Transport::Mcp
        .call(Command::Migrate, request, config)
        .await
        .success();
    assert_eq!(migrated, migrated_again);
    assert_eq!(migrated["revision"]["parent"], expected["head"]);
    assert_eq!(
        migrated["revision"]["recipe"]["renderer_version"],
        RENDERER_VERSION
    );
    assert_ne!(migrated["revision"]["id"], expected["head"]);
    assert_eq!(
        migrated["report"]["baseline_pixel_digest"],
        expected["pixel_digest"]
    );
    assert_eq!(
        migrated["report"]["baseline_renderer_version"],
        *historical_version
    );
    assert_eq!(
        migrated["report"]["candidate_renderer_version"],
        RENDERER_VERSION
    );
    assert!(migrated["report"]["comparison"].is_object());
    assert!(migrated["report"]["measurements"].is_object());

    let migrated_render = Transport::Mcp.call(Command::Render, json!({
        "document": archived.document, "revision": migrated["revision"]["id"], "quality": "exact"
    }), config).await.success();
    assert_eq!(
        migrated_render["pixel_digest"],
        migrated["report"]["candidate_pixel_digest"]
    );
    assert_eq!(
        migrated["report"]["pixel_identical"],
        migrated["report"]["baseline_pixel_digest"] == migrated["report"]["candidate_pixel_digest"]
    );
    let compare = json!({
        "document": archived.document, "revision": expected["head"],
        "other_revision": migrated["revision"]["id"], "mode": "statistics"
    });
    let stats = Transport::Cli
        .call(Command::Compare, compare.clone(), config)
        .await
        .success();
    let stats_mcp = Transport::Mcp
        .call(Command::Compare, compare, config)
        .await
        .success();
    assert_eq!(stats, stats_mcp);
    assert_eq!(
        stats["left_settings"]["renderer_version"],
        *historical_version
    );
    assert_eq!(
        stats["right_settings"]["renderer_version"],
        RENDERER_VERSION
    );
    assert_eq!(
        stats["comparison"]["channels"],
        migrated["report"]["comparison"]["channels"]
    );

    let promoted = Transport::Cli.call(Command::Save, json!({
        "document": archived.document, "revision": migrated["revision"]["id"], "expected_head": expected["head"]
    }), config).await.success();
    assert_eq!(promoted["revision"]["id"], migrated["revision"]["id"]);
    let reopened = Transport::Mcp
        .call(
            Command::Open,
            json!({"document": archived.document}),
            config,
        )
        .await
        .success();
    assert_eq!(reopened["head"], migrated["revision"]["id"]);
    let restored = Transport::Mcp.call(Command::Save, json!({
        "document": archived.document, "revision": expected["head"], "expected_head": migrated["revision"]["id"]
    }), config).await.success();
    assert_eq!(restored["revision"]["id"], expected["head"]);
    let described = archived.describe(config).await;
    assert!(
        described["revisions"]
            .get(migrated["revision"]["id"].as_str().unwrap())
            .is_some()
    );
    let mask_file = archived
        .document
        .join("blobs")
        .join(expected["mask_digest"].as_str().unwrap());
    assert_eq!(
        sha256(&fs::read(mask_file).unwrap()),
        expected["mask_digest"]
    );
}
