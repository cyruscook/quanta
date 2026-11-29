mod common;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use common::{CLI, fixture};
use serde_json::{Value, json};
use tempfile::TempDir;

struct Project {
    root: TempDir,
    document: PathBuf,
    cache: PathBuf,
    revision: String,
    source_digest: String,
}

impl Project {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut project = Self {
            document: root.path().join("photo.quanta"),
            cache: root.path().join("actions"),
            root,
            revision: String::new(),
            source_digest: String::new(),
        };
        let (body, trace) = project.success(
            "enabled",
            "open",
            json!({
                "document": project.document,
                "source": fixture("raster/asymmetric-rgba.png"),
            }),
        );
        assert_eq!(trace["decodes"], 1);
        project.revision = body["head"].as_str().unwrap().to_owned();
        project.source_digest = body["source"]["identity"]["digest"]
            .as_str()
            .unwrap()
            .to_owned();
        project
    }

    fn request(&self) -> Value {
        json!({"document": self.document, "revision": self.revision, "long_edge": 48})
    }

    fn process(&self, mode: &str) -> Command {
        let mut process = Command::new(CLI);
        process
            .env("QUANTA_CACHE_MODE", mode)
            .env("QUANTA_CACHE_DIR", &self.cache)
            .env("QUANTA_DISK_CACHE_BYTES", (32 * 1024 * 1024).to_string())
            .env("QUANTA_TRACE", "1");
        process
    }

    fn run(&self, mode: &str, command: &str, request: Value) -> (bool, Value, Value) {
        let mut child = self
            .process(mode)
            .args([command, "--json", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&request).unwrap())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        let diagnostic = String::from_utf8_lossy(&result.stderr)
            .lines()
            .find_map(|line| serde_json::from_str::<Value>(line).ok())
            .expect("opt-in request diagnostics");
        (
            result.status.success(),
            serde_json::from_slice(&result.stdout).unwrap(),
            diagnostic,
        )
    }

    fn success(&self, mode: &str, command: &str, request: Value) -> (Value, Value) {
        let (ok, body, trace) = self.run(mode, command, request);
        assert!(ok, "{command}: {body}");
        (body, trace)
    }

    fn control(&self, args: &[&str]) -> Value {
        let result = self
            .process("enabled")
            .arg("cache")
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        serde_json::from_slice(&result.stdout).unwrap()
    }
}

#[test]
fn disk_actions_survive_process_exit_and_repair_corruption() {
    let project = Project::new();
    let request = project.request();
    let (cold, work) = project.success("enabled", "render", request.clone());
    assert_eq!(work["decodes"], 1);
    assert_eq!(work["renders"], 1);
    assert_eq!(work["encodes"], 1);
    assert!(work["working_reserved_bytes"].as_u64().unwrap() > 0);
    assert_eq!(work["resource_rejections"], 0);
    let pixels = Path::new(cold["pixels"]["path"].as_str().unwrap());
    let preview = Path::new(cold["preview"]["path"].as_str().unwrap());
    let modified = fs::metadata(pixels).unwrap().modified().unwrap();

    let (warm, work) = project.success("enabled", "render", request.clone());
    assert_eq!(cold, warm);
    assert_eq!(work["decodes"], 0);
    assert_eq!(work["renders"], 0);
    assert_eq!(work["encodes"], 0);
    assert_eq!(work["disk_hits"], 2);
    assert_eq!(fs::metadata(pixels).unwrap().modified().unwrap(), modified);

    for entry in fs::read_dir(&project.cache).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|extension| extension == "result")
        {
            fs::write(path, b"corrupt cache entry").unwrap();
        }
    }
    fs::write(preview, b"corrupt preview").unwrap();
    assert_eq!(project.control(&["verify"])["invalid"], 2);
    let (repaired, work) = project.success("enabled", "render", request.clone());
    assert_eq!(repaired, cold);
    assert_eq!(work["disk_invalid"], 2);
    assert_eq!(work["renders"], 1);
    assert_eq!(
        common::sha256(&fs::read(preview).unwrap()),
        repaired["preview"]["digest"]
    );
    assert_eq!(project.control(&["verify"])["invalid"], 0);

    let (reference, work) = project.success("reference", "render", request);
    assert_eq!(reference, repaired);
    assert_eq!(work["disk_hits"], 0);
    assert_eq!(work["renders"], 1);
    assert_eq!(project.control(&["clear"])["remove_entries"], 2);
}

#[test]
fn explicit_targets_elide_pixels_and_warm_render_still_verifies_the_source() {
    let project = Project::new();
    let mut request = project.request();
    request["targets"] = json!(["preview"]);
    let (preview, _) = project.success("enabled", "render", request.clone());
    assert!(preview.get("pixels").is_none());
    assert!(preview["preview"]["path"].is_string());
    assert!(
        fs::read_dir(project.document.join("cache"))
            .unwrap()
            .all(|entry| entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext != "rgba-f32-le")),
    );
    let original = project
        .document
        .join("objects/sha256")
        .join(&project.source_digest[..2])
        .join(&project.source_digest[2..4])
        .join(&project.source_digest);
    fs::write(original, b"changed source").unwrap();
    let (ok, _, work) = project.run("enabled", "render", request);
    assert!(!ok);
    assert_eq!(work["disk_hits"], 0);
    assert_eq!(work["renders"], 0);
}

#[test]
fn measurement_and_export_reuse_verified_work_across_processes() {
    let project = Project::new();
    let request = project.request();
    let (measurement, first) = project.success("enabled", "measure", request.clone());
    let (repeated, second) = project.success("enabled", "measure", request.clone());
    assert_eq!(measurement, repeated);
    assert_eq!(first["measurements"], 1);
    assert_eq!(second["measurements"], 0);
    assert_eq!(second["renders"], 0);
    assert_eq!(second["decodes"], 0);
    let (replayed, replay) = project.success(
        "enabled",
        "measure",
        json!({
            "document": project.document,
            "revision": project.revision,
            "frame": measurement["frame"]["id"],
        }),
    );
    assert_eq!(replayed, measurement);
    assert_eq!(replay["measurements"], 0);

    let mut export_request = request;
    let first_path = project.root.path().join("first.png");
    let second_path = project.root.path().join("second.png");
    export_request["destination"] = json!(first_path);
    let (original, output) = project.success("enabled", "export", export_request.clone());
    assert_eq!(output["encodes"], 1);
    export_request["destination"] = json!(second_path);
    let (copy, output) = project.success("enabled", "export", export_request.clone());
    assert_eq!(original["digest"], copy["digest"]);
    assert_eq!(output["encodes"], 0);
    assert_eq!(
        fs::read(first_path).unwrap(),
        fs::read(second_path).unwrap()
    );
    let (success, reply, _) = project.run("enabled", "export", export_request);
    assert!(!success);
    assert_eq!(reply["error"]["code"], "destination_conflict");
}
