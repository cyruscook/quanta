//! Bridge to the released 0.0.1 CPU renderer without giving it the current document.

use std::{
    collections::BTreeSet,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use quanta_core::{
    Error, Frame, LEGACY_RENDERER_VERSION, MaskKind, OperationSchema, RENDERER_VERSION, Recipe,
    Result, operation_schema_for_renderer, sha256,
};
use quanta_render::{PIXEL_FORMAT, RenderSettings, RenderSpec, Rendered};
use quanta_store::{Manifest, Store};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use tempfile::TempDir;

use crate::{MeasureRequest, MeasureResult, RenderContext, read_source, to_json};

const VERSION: &str = "0.0.1";
const SNAPSHOT_FORMAT: u32 = 1;
const CONFIG: &str = "QUANTA_RENDERER_0_0_1";
const OPERATIONS: &[&str] = &[
    "white_balance",
    "exposure",
    "crop",
    "rotate",
    "flip",
    "sharpen",
];
const RENDER_FIELDS: &[&str] = &[
    "long_edge",
    "width",
    "height",
    "region",
    "profile",
    "quality",
    "overlay",
    "coverage",
];

pub(crate) fn available(recipe: &Recipe) -> bool {
    recipe.renderer_available() || executable(recipe).is_ok()
}

pub(crate) fn supports_operation(recipe: &Recipe, operation: &OperationSchema) -> bool {
    match recipe.renderer_version.as_str() {
        RENDERER_VERSION => true,
        LEGACY_RENDERER_VERSION => operation_schema_for_renderer(
            &operation.kind,
            operation.version,
            LEGACY_RENDERER_VERSION,
        )
        .is_ok(),
        VERSION => operation.version == 1 && OPERATIONS.contains(&operation.kind.as_str()),
        _ => false,
    }
}

pub(crate) fn render_revision(
    store: &Store,
    manifest: &Manifest,
    revision: &str,
    settings: &RenderSpec,
    extra_mask: Option<&str>,
) -> Result<Rendered> {
    let recipe = &manifest.revision(revision)?.recipe;
    if recipe.renderer_available() {
        let context = RenderContext::load(store, manifest, &[revision], settings, extra_mask)?;
        return context.render(manifest, revision, settings);
    }
    let executable = executable(recipe)?;
    let snapshot = Snapshot::stage(store, manifest, revision, settings, extra_mask)?;
    let request = request(revision, settings, &snapshot.document)?;
    let receipt: HistoricalRender = invoke(&executable, "render", request)?;
    validate_frame(manifest, revision, &receipt.frame, &receipt.settings)?;
    let pixels = snapshot.read_pixels(&receipt)?;
    Ok(Rendered {
        frame: receipt.frame,
        settings: receipt.settings,
        pixel_digest: receipt.pixel_digest,
        pixels,
    })
}

pub(crate) fn measure(
    store: &Store,
    manifest: &Manifest,
    measurement: &MeasureRequest,
) -> Result<MeasureResult> {
    if measurement.measurement.black_threshold_srgb8.is_some() {
        return Err(Error::new(
            "unsupported_measurement",
            "Joint RGB black measurements require a built-in renderer",
        )
        .field("measurement.black_threshold_srgb8"));
    }
    let revision = &measurement.revision;
    let recipe = &manifest.revision(revision)?.recipe;
    let executable = executable(recipe)?;
    let snapshot = Snapshot::stage(
        store,
        manifest,
        revision,
        &measurement.settings,
        measurement.measurement.mask.as_deref(),
    )?;
    let mut request = request(revision, &measurement.settings, &snapshot.document)?;
    request.insert("measurement".into(), to_json(&measurement.measurement)?);
    let mut result: MeasureResult = invoke(&executable, "measure", request)?;
    validate_frame(manifest, revision, &result.frame, &result.settings)?;
    if result.revision != *revision || result.measurement.frame != result.frame.id {
        return Err(failed(
            "Historical measurement does not match its requested frame",
        ));
    }
    result.document = store.root().to_path_buf();
    Ok(result)
}

fn executable(recipe: &Recipe) -> Result<PathBuf> {
    let unavailable = |reason| {
        // This function is called only for recipes whose renderer is not built in.
        let error = recipe.require_renderer().expect_err("historical renderer");
        if recipe.renderer_version == VERSION {
            error
                .detail("renderer_config", CONFIG)
                .detail("reason", reason)
        } else {
            error
        }
    };
    if recipe.renderer_version != VERSION {
        return Err(unavailable(""));
    }
    let path = env::var_os(CONFIG)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            unavailable("Set the renderer configuration to an absolute executable path")
        })?;
    let version = process(&path)
        .arg("--version")
        .output()
        .map_err(|_| unavailable("Cannot start the configured executable"))?;
    if !version.status.success() || version.stdout.trim_ascii() != b"quanta 0.0.1" {
        return Err(unavailable(
            "The configured executable must identify as quanta 0.0.1",
        ));
    }
    Ok(path)
}

fn process(executable: &Path) -> Command {
    let mut process = Command::new(executable);
    process
        .env_remove(CONFIG)
        .env("QUANTA_DISABLE_INFERENCE", "1");
    process
}

fn invoke<T: DeserializeOwned>(
    executable: &Path,
    command: &str,
    request: Map<String, Value>,
) -> Result<T> {
    let body = serde_json::to_vec(&request).map_err(failure)?;
    let mut child = process(executable)
        .args([command, "--json", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failure)?;
    if let Err(error) = child.stdin.take().expect("piped input").write_all(&body) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(failure(error));
    }
    let output = child.wait_with_output().map_err(failure)?;
    if output.status.success() {
        return serde_json::from_slice(&output.stdout).map_err(failure);
    }
    #[derive(Deserialize)]
    struct ErrorResponse {
        error: Error,
    }
    match serde_json::from_slice::<ErrorResponse>(&output.stdout) {
        Ok(response) => Err(response.error),
        Err(_) => Err(
            failed("Historical renderer exited without a structured result")
                .detail("exit_status", output.status.to_string()),
        ),
    }
}

fn request(revision: &str, settings: &RenderSpec, document: &Path) -> Result<Map<String, Value>> {
    let mut request = Map::new();
    request.insert("document".into(), to_json(document)?);
    request.insert("revision".into(), to_json(revision)?);
    let settings = to_json(settings)?;
    let defaults = to_json(RenderSpec::default())?;
    let fields = settings
        .as_object()
        .expect("render settings are a request object");
    for (field, value) in fields {
        if RENDER_FIELDS.contains(&field.as_str()) {
            request.insert(field.clone(), value.clone());
        } else if defaults.get(field) != Some(value) {
            return Err(Error::new(
                "unsupported_render_setting",
                "This render setting requires a newer renderer",
            )
            .field(field)
            .detail("required_renderer_version", VERSION));
        }
    }
    Ok(request)
}

fn validate_frame(
    manifest: &Manifest,
    revision: &str,
    frame: &Frame,
    settings: &RenderSettings,
) -> Result<()> {
    if frame.revision != revision
        || frame.source_fingerprint != manifest.source.identity.fingerprint()
        || settings.renderer_version != VERSION
        || settings.pixel_format != PIXEL_FORMAT
    {
        return Err(failed(
            "Historical renderer result has an incompatible frame or pixel format",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct HistoricalRender {
    frame: Frame,
    settings: RenderSettings,
    pixel_digest: String,
    pixels: HistoricalPixels,
}

#[derive(Deserialize)]
struct HistoricalPixels {
    path: PathBuf,
    digest: String,
    format: String,
}

struct Snapshot {
    _directory: TempDir,
    document: PathBuf,
}

impl Snapshot {
    fn stage(
        store: &Store,
        original: &Manifest,
        revision: &str,
        settings: &RenderSpec,
        extra_mask: Option<&str>,
    ) -> Result<Self> {
        let directory = tempfile::tempdir().map_err(failure)?;
        let root = directory.path().canonicalize().map_err(failure)?;
        let document = root.join("snapshot.quanta");
        let blobs = document.join("blobs");
        fs::create_dir_all(&blobs).map_err(failure)?;
        let assets = Assets::collect(original, revision, settings, extra_mask)?;
        for digest in assets.blobs {
            fs::write(blobs.join(digest), store.read_blob(digest)?).map_err(failure)?;
        }
        let source = read_source(&original.source.locator)?;
        store.verify_source_bytes(&source)?;
        let locator = root.join("original-photo");
        fs::write(&locator, source).map_err(failure)?;
        let mut manifest = original.clone();
        manifest.version = SNAPSHOT_FORMAT;
        manifest.head = revision.into();
        manifest.source.locator = locator;
        manifest
            .revisions
            .retain(|id, _| assets.revisions.contains(id.as_str()));
        manifest
            .masks
            .retain(|id, _| assets.masks.contains(id.as_str()));
        // Historical render and measure use the source mapping on each mask.
        // The old binary recreates the result frame in the temporary store.
        manifest.frames.clear();
        manifest.frame_settings.clear();
        manifest.inferences.clear();
        let file = fs::File::create(document.join("manifest.json")).map_err(failure)?;
        serde_json::to_writer(file, &manifest).map_err(failure)?;
        Ok(Self {
            _directory: directory,
            document,
        })
    }

    fn read_pixels(&self, receipt: &HistoricalRender) -> Result<Vec<[f32; 4]>> {
        let path = receipt.pixels.path.canonicalize().map_err(failure)?;
        let byte_count = u64::from(receipt.frame.width)
            .checked_mul(u64::from(receipt.frame.height))
            .and_then(|count| count.checked_mul(16));
        let matches = |length| byte_count == Some(length) && length != 0;
        if !path.starts_with(self.document.join("cache"))
            || receipt.pixels.format != PIXEL_FORMAT
            || !matches(fs::metadata(&path).map_err(failure)?.len())
        {
            return Err(failed("Unexpected historical pixel artifact"));
        }
        let bytes = fs::read(path).map_err(failure)?;
        if !matches(bytes.len() as u64)
            || receipt.pixel_digest != receipt.pixels.digest
            || sha256(&bytes) != receipt.pixel_digest
        {
            return Err(failed(
                "Historical pixel artifact failed digest verification",
            ));
        }
        Ok(bytes
            .chunks_exact(16)
            .map(|sample| {
                [0, 4, 8, 12].map(|offset| {
                    f32::from_le_bytes(
                        sample[offset..offset + 4]
                            .try_into()
                            .expect("four channel bytes"),
                    )
                })
            })
            .collect())
    }
}

#[derive(Default)]
struct Assets<'a> {
    revisions: BTreeSet<&'a str>,
    masks: BTreeSet<&'a str>,
    blobs: BTreeSet<&'a str>,
}

impl<'a> Assets<'a> {
    fn collect(
        manifest: &'a Manifest,
        revision: &'a str,
        settings: &'a RenderSpec,
        extra_mask: Option<&'a str>,
    ) -> Result<Self> {
        let mut assets = Self::default();
        let mut revisions = vec![revision];
        let mut masks: Vec<_> = [
            settings.overlay.as_deref(),
            settings.coverage.as_deref(),
            extra_mask,
        ]
        .into_iter()
        .flatten()
        .collect();
        while !revisions.is_empty() || !masks.is_empty() {
            while let Some(id) = revisions.pop() {
                if !assets.revisions.insert(id) {
                    continue;
                }
                let revision = manifest.revision(id)?;
                if revision.recipe.renderer_version != VERSION {
                    return Err(Error::new(
                        "renderer_mismatch",
                        "The historical renderer cannot load a dependency from another renderer",
                    )
                    .field("revision")
                    .detail("revision", id)
                    .detail(
                        "required_renderer_version",
                        revision.recipe.renderer_version.as_str(),
                    ));
                }
                masks.extend(
                    revision
                        .recipe
                        .operations
                        .iter()
                        .filter_map(|node| node.mask.as_deref()),
                );
            }
            while let Some(id) = masks.pop() {
                if !assets.masks.insert(id) {
                    continue;
                }
                let mask = manifest.mask(id)?;
                if mask.source_to_frame.is_none() {
                    return Err(Error::new(
                        "frame_mismatch",
                        "The historical renderer requires an affine mask frame",
                    )
                    .field("mask")
                    .detail("mask", id)
                    .detail("required_renderer_version", VERSION));
                }
                match &mask.kind {
                    MaskKind::Combine { left, right, .. } => {
                        masks.extend([left.as_str(), right.as_str()])
                    }
                    MaskKind::LuminanceRange {
                        upstream_revision, ..
                    } => revisions.push(upstream_revision),
                    MaskKind::Raster { digest, .. } => {
                        assets.blobs.insert(digest);
                    }
                    _ => {}
                }
            }
        }
        Ok(assets)
    }
}

fn failed(message: impl Into<String>) -> Error {
    Error::new("legacy_renderer_failed", message)
        .field("renderer_version")
        .detail("required_renderer_version", VERSION)
}

fn failure(error: impl std::fmt::Display) -> Error {
    failed(format!("Historical renderer bridge failed: {error}"))
}
