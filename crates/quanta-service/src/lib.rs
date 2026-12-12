#[cfg(feature = "native")]
mod action_cache;
#[cfg(feature = "native")]
mod artifacts;
mod command;
#[cfg(feature = "native")]
mod compare;
mod discover;
#[cfg(feature = "native")]
mod evaluation;
#[cfg(feature = "native")]
mod export;
pub mod grade;
#[cfg(feature = "native")]
mod grade_native;
#[cfg(feature = "native")]
mod neutral_patch;
mod requests;
mod results;
mod retouch;
#[cfg(feature = "native")]
mod review_app;
#[cfg(feature = "native")]
mod review_link;
#[cfg(feature = "native")]
mod review_wait;
#[cfg(feature = "native")]
mod schedule;
#[cfg(feature = "native")]
mod segment;
#[cfg(feature = "native")]
mod trace;

pub mod portable;

pub use command::Command;
pub use quanta_core::{Error, Result};
pub use requests::*;
pub use results::*;
#[cfg(feature = "native")]
pub use review_app::{
    ReviewAppAccess, ReviewAppLaunch, ReviewAppOpenRequest, ReviewAppPreviewInfo,
    ReviewAppPreviewRequest, ReviewAppSubmitRequest, ReviewAppSubmitResult,
};
#[cfg(feature = "native")]
pub use review_wait::{ReviewWaitRequest, ReviewWaitResult};

#[cfg(feature = "native")]
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(feature = "native")]
use quanta_core::{Frame, MaskKind, Revision, sha256};
#[cfg(feature = "native")]
use quanta_render::{MeasureStage, OutputProfile, RenderSpec, create_mask};
#[cfg(feature = "native")]
use quanta_store::{Manifest, SourceStorage, Store};
#[cfg(feature = "native")]
use serde_json::Value;

#[cfg(feature = "native")]
use portable::{
    parse_request as parse, record_frame, source_mode, source_profile_digests, to_json,
};

#[cfg(feature = "native")]
#[derive(Clone, Debug, Default)]
pub struct Service {
    engine: Arc<evaluation::Engine>,
    inference: Arc<quanta_ml::WorkerPool>,
    cancellation: schedule::Cancellation,
    linked_source: Option<PathBuf>,
    studio_reviews: bool,
}

#[cfg(feature = "native")]
impl Service {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn one_shot() -> Self {
        Self {
            engine: Arc::new(evaluation::Engine::new(false)),
            inference: Arc::default(),
            linked_source: None,
            studio_reviews: false,
            cancellation: schedule::Cancellation::default(),
        }
    }

    pub fn execute(&self, command: Command, body: Value) -> Result<Value> {
        trace::command(command.name(), || self.execute_request(command, body))
    }

    fn execute_request(&self, command: Command, mut body: Value) -> Result<Value> {
        command.require_known_fields(&body)?;
        if let Some(path) = body
            .as_object_mut()
            .and_then(|body| body.remove("linked_source"))
        {
            let Some(path) = path.as_str() else {
                return Err(
                    Error::new("invalid_request", "Linked source must be a path")
                        .field("linked_source"),
                );
            };
            return self
                .with_linked_source(PathBuf::from(path))
                .execute_command(command, body);
        }
        self.execute_command(command, body)
    }

    pub fn with_request_cancellation(
        &self,
        is_cancelled: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        let mut service = self.clone();
        service.cancellation = schedule::Cancellation::new(is_cancelled);
        service
    }

    pub fn with_linked_source(&self, source: PathBuf) -> Self {
        let mut service = self.clone();
        service.linked_source = Some(source);
        service
    }

    fn open_store(&self, document: &Path) -> Result<Store> {
        self.open_snapshot(document).map(|(store, _)| store)
    }

    fn open_snapshot(&self, document: &Path) -> Result<(Store, Manifest)> {
        let (store, manifest) = Store::open_snapshot(document)?;
        Ok((self.authorize_source(store, &manifest)?, manifest))
    }

    fn authorize_source(&self, store: Store, manifest: &Manifest) -> Result<Store> {
        if matches!(manifest.source_storage, SourceStorage::Linked { .. })
            && let Some(source) = &self.linked_source
        {
            return store.authorize_linked_source(source);
        }
        Ok(store)
    }

    fn execute_command(&self, command: Command, body: Value) -> Result<Value> {
        match command {
            Command::Open => to_json(self.open(parse(body)?)?),
            Command::Describe => to_json(self.describe(parse(body)?)?),
            Command::Discover => to_json(self.discover(parse(body)?)?),
            Command::Apply => to_json(self.apply_with_warnings(parse(body)?)?),
            Command::Mask => to_json(self.mask(parse(body)?)?),
            Command::Segment => to_json(self.segment(parse(body)?)?),
            Command::Grade => to_json(self.grade(parse(body)?)?),
            Command::Render => to_json(self.render(parse(body)?)?),
            Command::Measure => to_json(self.measure(parse(body)?)?),
            Command::NeutralPatch => to_json(self.neutral_patch(parse(body)?)?),
            Command::Compare => to_json(self.compare(parse(body)?)?),
            Command::Save => to_json(self.save(parse(body)?)?),
            Command::Label => to_json(self.label(parse(body)?)?),
            Command::Export => to_json(self.export(parse(body)?)?),
            Command::ReviewLink => to_json(self.review_link(parse(body)?)?),
            Command::ReviewCreate => to_json(self.review_create(parse(body)?)?),
            Command::ReviewRead => to_json(self.review_read(parse(body)?)?),
            Command::ReviewWait => to_json(self.review_wait(parse(body)?)?),
            Command::Verify => to_json(self.verify(parse(body)?)?),
            Command::Explain => to_json(self.explain(parse(body)?)?),
            Command::Backup | Command::Restore => to_json(self.snapshot(parse(body)?)?),
        }
    }

    pub fn cache_control(&self, action: &str, dry_run: bool) -> Result<Value> {
        let report = match (action, dry_run) {
            ("stats", false) => self.engine.disk.stats(false),
            ("verify", false) => self.engine.disk.stats(true),
            ("prune", _) => self.engine.disk.prune(dry_run, false),
            ("clear", false) => self.engine.disk.prune(false, true),
            _ => {
                return Err(Error::new(
                    "invalid_request",
                    "Use cache stats, verify, prune [--dry-run], or clear",
                )
                .field("arguments"));
            }
        }
        .map_err(|error| Error::new("cache_io", error.to_string()))?;
        to_json(report)
    }

    pub fn open(&self, request: OpenRequest) -> Result<DescribeResult> {
        let (store, manifest) = match Store::open_snapshot(&request.document) {
            Ok((mut store, mut manifest)) => {
                if request
                    .plane
                    .is_some_and(|plane| plane != manifest.source.identity.plane)
                {
                    return Err(open_interpretation_error("plane"));
                }
                if let Some(interpretation) = request.interpretation.as_deref()
                    && Some(interpretation) != manifest.source.interpretation_override.as_deref()
                {
                    return Err(open_interpretation_error("interpretation"));
                }
                match (
                    &manifest.source_storage,
                    request.relink,
                    request.source.as_deref(),
                ) {
                    (SourceStorage::Managed { .. }, true, _)
                    | (SourceStorage::Managed { .. }, _, Some(_)) => {
                        return Err(Error::new(
                            "invalid_request",
                            "An embedded source is fixed when the project is created",
                        )
                        .field("source"));
                    }
                    (SourceStorage::Linked { .. }, true, Some(source)) => {
                        let source = canonical_source(source)?;
                        require_source_outside_managed_paths(store.root(), &source)?;
                        manifest = store.relink(&source)?;
                        store = store.authorize_linked_source(&source)?;
                    }
                    (SourceStorage::Linked { .. }, true, None) => {
                        return Err(Error::new(
                            "invalid_request",
                            "Relinking requires the source path",
                        )
                        .field("source"));
                    }
                    (SourceStorage::Linked { .. }, false, source) => {
                        if let Some(source) = source.or(self.linked_source.as_deref()) {
                            store = store.authorize_linked_source(source)?;
                        }
                    }
                    (SourceStorage::Managed { .. }, false, None) => {}
                }
                store.verify_source_from(&manifest)?;
                (store, manifest)
            }
            Err(error) if error.code == "document_not_found" && !request.relink => {
                let source = request.source.ok_or(error)?;
                let path = canonical_source(&source)?;
                if let Ok(document) = request.document.canonicalize() {
                    require_source_outside_managed_paths(&document, &path)?;
                }
                let _reservation = self.engine.reserve_import(&self.cancellation)?;
                let bytes = read_source(&path)?;
                let source_digest = sha256(&bytes);
                let decoded = self.engine.decode(
                    &bytes,
                    &source_digest,
                    request.plane,
                    request.interpretation.as_deref(),
                )?;
                let (source, recipe) =
                    portable::initial_recipe(source_digest, &decoded.info, request.interpretation)?;
                let storage = match request.source_mode {
                    SourceMode::Managed => SourceStorage::Managed {
                        byte_length: Some(bytes.len() as u64),
                        provenance: Some(path),
                    },
                    SourceMode::Linked => SourceStorage::Linked { locator: path },
                };
                let store =
                    Store::create_with_storage(&request.document, source, &bytes, recipe, storage)?;
                let manifest = store.read()?;
                (store, manifest)
            }
            Err(error) => return Err(error),
        };
        let (models, model_discovery_error) = segment::discover_models();
        portable::describe(
            manifest,
            DescribeRequest {
                document: store.root().to_path_buf(),
                revision: None,
                operation: None,
                version: None,
            },
            models,
            model_discovery_error,
            quanta_io::codec_support(),
        )
    }

    pub fn verify(&self, request: VerifyRequest) -> Result<VerifyResult> {
        let store = self.open_store(&request.document)?;
        Ok(VerifyResult {
            document: store.root().to_path_buf(),
            verification: store.verify()?,
        })
    }

    pub fn explain(&self, request: ExplainRequest) -> Result<ExplainResult> {
        let (store, manifest) = self.open_snapshot(&request.document)?;
        self.evaluation_for(
            &store,
            &manifest,
            &[&request.revision],
            &request.settings,
            None,
            if request.dehaze_node.is_some() {
                evaluation::Work::InspectDehaze
            } else {
                evaluation::Work::Segment
            },
        )?
        .explain(
            &request.revision,
            &request.settings,
            request.dehaze_node.as_deref(),
        )
    }

    pub fn snapshot(&self, request: DocumentSnapshotRequest) -> Result<DocumentSnapshotResult> {
        let store = self.open_store(&request.document)?;
        let snapshot = store.snapshot_with_reviews(
            &request.destination,
            request.bundle_source,
            &request.review_revisions,
        )?;
        let manifest = snapshot.read()?;
        Ok(DocumentSnapshotResult {
            document: snapshot.root().to_path_buf(),
            manifest_version: manifest.version,
            source_mode: source_mode(&manifest.source_storage),
            head: manifest.head,
        })
    }

    pub fn describe(&self, request: DescribeRequest) -> Result<DescribeResult> {
        let (store, manifest) = Store::open_snapshot(&request.document)?;
        let (models, model_discovery_error) = segment::discover_models();
        let mut described = portable::describe(
            manifest,
            DescribeRequest {
                document: store.root().to_path_buf(),
                ..request
            },
            models,
            model_discovery_error,
            quanta_io::codec_support(),
        )?;
        described.model_packs = vec![grade_native::grade_availability()];
        Ok(described)
    }

    pub fn apply(&self, request: ApplyRequest) -> Result<RevisionResult> {
        let applied = self.apply_with_warnings(request)?;
        Ok(RevisionResult {
            document: applied.document,
            revision: applied.revision,
        })
    }

    pub fn apply_with_warnings(&self, request: ApplyRequest) -> Result<ApplyResult> {
        let (store, manifest) = self.open_snapshot(&request.document)?;
        store.verify_source_from(&manifest)?;
        let mut edits = request.edits;
        portable::prepare_edits(&manifest, &request.base_revision, &mut edits)?;
        let (revision, warnings) =
            store.apply_checked_with(&request.base_revision, &edits, portable::check_candidate)?;
        Ok(ApplyResult {
            document: store.root().to_path_buf(),
            revision,
            warnings,
        })
    }

    pub fn save(&self, request: SaveRequest) -> Result<RevisionResult> {
        let store = Store::open(&request.document)?;
        let revision = store.save(&request.revision, &request.expected_head)?;
        Ok(revision_result(&store, revision))
    }

    pub fn label(&self, request: LabelRequest) -> Result<RevisionResult> {
        let store = Store::open(&request.document)?;
        let revision = store.set_revision_label(&request.revision, &request.label)?;
        Ok(revision_result(&store, revision))
    }

    pub fn mask(&self, request: MaskRequest) -> Result<MaskResult> {
        let (store, manifest) = self.open_snapshot(&request.document)?;
        let document = store.root().to_path_buf();
        store.verify_source_from(&manifest)?;
        let mask = store.transact(|manifest| {
            let frame = manifest.frame(&request.frame)?;
            validate_mask_geometry(manifest, frame, &request.geometry)?;
            let mask = create_mask(frame, request.geometry)?;
            manifest.masks.insert(mask.id.clone(), mask.clone());
            Ok(mask)
        })?;
        Ok(MaskResult { document, mask })
    }

    pub fn render(&self, request: RenderRequest) -> Result<RenderResult> {
        let (want_pixels, want_preview) = render_targets(request.targets.as_deref())?;
        if request.targets.is_some()
            && want_preview
            && request.settings.profile == OutputProfile::Working
        {
            return Err(
                Error::new("invalid_request", "Preview requires an output profile")
                    .field("profile"),
            );
        }
        let (store, manifest) = self.open_snapshot(&request.document)?;
        let document = store.root().to_path_buf();
        let context = self.evaluation_for(
            &store,
            &manifest,
            &[&request.revision],
            &request.settings,
            None,
            evaluation::Work::Render {
                preview: want_preview,
            },
        )?;
        let rendered = context.render(&request.revision, &request.settings)?;
        let pixels = want_pixels
            .then(|| artifacts::pixels(&document, &rendered))
            .transpose()?;
        let preview = if want_preview {
            artifacts::output_preview(
                &self.engine,
                &document,
                &rendered.frame,
                &rendered.pixels,
                &rendered.pixel_digest,
                request.settings.profile,
            )?
        } else {
            None
        };
        persist_frame(&store, &manifest, &rendered.frame, &request.settings)?;
        if let Some(preview) = &preview
            && request.settings.region.is_none()
            && request.settings.overlay.is_none()
            && request.settings.coverage.is_none()
            && request.settings.proof.is_none()
            && request.settings.gamut_mapping.is_none()
            && request.settings.background.is_none()
            && request.settings.profile == OutputProfile::Srgb
        {
            artifacts::index_preview(
                &document,
                &rendered,
                &manifest.source.identity.digest,
                preview,
            )?;
        }
        Ok(RenderResult {
            document,
            revision: request.revision,
            frame: rendered.frame.clone(),
            settings: rendered.settings.clone(),
            pixel_digest: rendered.pixel_digest.clone(),
            pixels,
            preview,
        })
    }

    pub fn measure(&self, mut request: MeasureRequest) -> Result<MeasureResult> {
        if request.frame.is_none() && request.measurement.stage == MeasureStage::Working {
            request.settings.profile = OutputProfile::Working;
        }
        if request.frame.is_none()
            && request.measurement.stage == MeasureStage::Output
            && request.settings.profile == OutputProfile::Working
        {
            return Err(Error::new(
                "invalid_request",
                "Output measurements require an output profile",
            )
            .field("profile"));
        }
        let (store, manifest) = self.open_snapshot(&request.document)?;
        let retained_frame = if let Some(id) = request.frame.as_deref() {
            if request.settings != RenderSpec::default() {
                return Err(Error::new(
                    "invalid_request",
                    "A retained frame already specifies its render settings",
                )
                .field("frame"));
            }
            let frame = manifest.frame(id)?;
            if frame.revision != request.revision {
                return Err(measure_frame_error(id));
            }
            request.settings = manifest
                .frame_settings
                .get(id)
                .cloned()
                .ok_or_else(|| measure_frame_error(id))
                .and_then(|value| {
                    serde_json::from_value(value).map_err(|_| measure_frame_error(id))
                })?;
            let requires_working = request.measurement.stage == MeasureStage::Working;
            let requires_output = request.measurement.stage == MeasureStage::Output;
            if (requires_working && request.settings.profile != OutputProfile::Working)
                || (requires_output && request.settings.profile == OutputProfile::Working)
            {
                return Err(measure_frame_error(id));
            }
            Some(frame)
        } else {
            None
        };
        let document = store.root().to_path_buf();
        let context = self.evaluation_for(
            &store,
            &manifest,
            &[&request.revision],
            &request.settings,
            request.measurement.mask.as_deref(),
            evaluation::Work::Measure(&request.measurement),
        )?;
        let rendered = context.render(&request.revision, &request.settings)?;
        if let Some(frame) = retained_frame
            && frame != &rendered.frame
        {
            return Err(measure_frame_error(&frame.id));
        }
        let measurement = context.measure(&rendered, &request.measurement)?;
        persist_frame(&store, &manifest, &rendered.frame, &request.settings)?;
        Ok(MeasureResult {
            document,
            revision: request.revision,
            frame: rendered.frame.clone(),
            settings: rendered.settings.clone(),
            measurement,
        })
    }
}

#[cfg(feature = "native")]
fn measure_frame_error(id: &str) -> Error {
    Error::new(
        "frame_mismatch",
        "The retained frame does not match this measurement",
    )
    .field("frame")
    .detail("frame", id)
}

#[cfg(feature = "native")]
fn render_targets(targets: Option<&[RenderTarget]>) -> Result<(bool, bool)> {
    let Some(targets) = targets else {
        return Ok((true, true));
    };
    if targets.is_empty()
        || targets.len() > 3
        || targets
            .iter()
            .enumerate()
            .any(|(index, target)| targets[..index].contains(target))
    {
        return Err(Error::new(
            "invalid_request",
            "Choose one to three distinct render targets",
        )
        .field("targets"));
    }
    Ok((
        targets.contains(&RenderTarget::Pixels),
        targets.contains(&RenderTarget::Preview),
    ))
}

#[cfg(feature = "native")]
fn canonical_source(path: &Path) -> Result<PathBuf> {
    path.canonicalize()
        .map_err(|error| source_io_error(error, path))
}

#[cfg(feature = "native")]
fn open_interpretation_error(field: &str) -> Error {
    Error::new(
        "invalid_request",
        "A reopened document uses the interpretation and plane recorded at creation",
    )
    .field(field)
}

#[cfg(feature = "native")]
fn require_source_outside_managed_paths(document: &Path, path: &Path) -> Result<()> {
    if is_managed_path(document, path) {
        return Err(Error::new(
            "invalid_source",
            "The source overlaps files managed by the document store",
        )
        .field("source")
        .detail("path", path.display().to_string()));
    }
    Ok(())
}

#[cfg(feature = "native")]
fn is_managed_path(document: &Path, path: &Path) -> bool {
    path.strip_prefix(document)
        .ok()
        .and_then(|relative| relative.components().next())
        .and_then(|component| component.as_os_str().to_str())
        .is_some_and(|name| {
            [
                ".lock",
                ".inference",
                "manifest.json",
                "cache",
                "objects",
                "review",
            ]
            .iter()
            .any(|protected| {
                if cfg!(windows) {
                    name.eq_ignore_ascii_case(protected)
                } else {
                    name == *protected
                }
            })
        })
}

#[cfg(feature = "native")]
fn read_source(path: &Path) -> Result<Vec<u8>> {
    const MAX_IMPORT_BYTES: u64 = isize::MAX as u64;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options
        .open(path)
        .map_err(|error| source_io_error(error, path))?;
    let metadata = file
        .metadata()
        .map_err(|error| source_io_error(error, path))?;
    if !metadata.is_file() {
        return Err(Error::new("invalid_source", "Source must be a regular file").field("source"));
    }
    if metadata.len() > MAX_IMPORT_BYTES {
        return Err(Error::new(
            "resource_limit",
            "Source size exceeds the addressable input buffer",
        )
        .field("source")
        .detail("max_bytes", MAX_IMPORT_BYTES));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(metadata.len() as usize)
        .map_err(|_| {
            Error::new(
                "resource_limit",
                "Insufficient memory for the source import",
            )
            .field("source")
        })?;
    file.take(metadata.len() + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| source_io_error(error, path))?;
    if bytes.len() as u64 != metadata.len() {
        return Err(
            Error::new("source_changed", "Source size changed during import")
                .field("source")
                .retryable(true),
        );
    }
    Ok(bytes)
}

#[cfg(feature = "native")]
fn source_io_error(error: std::io::Error, path: &Path) -> Error {
    let code = if error.kind() == std::io::ErrorKind::NotFound {
        "source_not_found"
    } else {
        "io_error"
    };
    Error::new(code, error.to_string())
        .field("source")
        .detail("path", path.display().to_string())
}

#[cfg(feature = "native")]
fn revision_result(store: &Store, revision: Revision) -> RevisionResult {
    RevisionResult {
        document: store.root().to_path_buf(),
        revision,
    }
}

#[cfg(feature = "native")]
fn persist_frame(
    store: &Store,
    manifest: &Manifest,
    frame: &Frame,
    settings: &RenderSpec,
) -> Result<()> {
    if manifest.frames.get(&frame.id) == Some(frame)
        && manifest.frame_settings.contains_key(&frame.id)
    {
        return Ok(());
    }
    store.transact(|manifest| record_frame(manifest, frame, settings))
}

#[cfg(feature = "native")]
fn validate_mask_geometry(manifest: &Manifest, frame: &Frame, kind: &MaskKind) -> Result<()> {
    for (role, id) in kind.child_masks() {
        let field = format!("geometry.{role}");
        let mask = manifest.mask(id).map_err(|error| error.field(&field))?;
        if mask.source_fingerprint != frame.source_fingerprint {
            return Err(
                Error::new("mask_source_mismatch", "Mask belongs to another source")
                    .field(field)
                    .detail("mask_id", id),
            );
        }
    }
    if let Some(upstream_revision) = kind.upstream_revision() {
        manifest
            .revision(upstream_revision)
            .map_err(|error| error.field("geometry.upstream_revision"))?;
    }
    if matches!(kind, MaskKind::Raster { .. }) {
        return Err(Error::new(
            "invalid_request",
            "Raster coverage is materialized by segment",
        )
        .field("geometry.type"));
    }
    Ok(())
}
