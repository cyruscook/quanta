mod artifacts;
mod command;
mod compare;
mod discover;
mod export;
mod legacy;
mod migration;
mod requests;
mod results;
mod retouch;
mod review_link;
mod segment;

pub use command::Command;
pub use quanta_core::{Error, Result};
pub use requests::*;
pub use results::*;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use quanta_core::{
    Frame, LEGACY_RENDERER_VERSION, MaskKind, RENDERER_VERSION, Recipe, Revision, Source,
    SourceIdentity, available_operations_for_renderer, operation_masks,
    operation_schema_for_renderer, sha256,
};
use quanta_io::DecodedImage;
use quanta_render::{
    MaskResources, MeasureStage, OutputProfile, RenderSpec, Rendered, create_mask,
};
use quanta_store::{Manifest, Store};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct Service;

impl Service {
    pub fn new() -> Self {
        Self
    }

    pub fn execute(&self, command: Command, body: Value) -> Result<Value> {
        command.require_known_fields(&body)?;
        match command {
            Command::Open => to_json(self.open(parse(body)?)?),
            Command::Describe => to_json(self.describe(parse(body)?)?),
            Command::Discover => to_json(self.discover(parse(body)?)?),
            Command::Apply => to_json(self.apply(parse(body)?)?),
            Command::Migrate => to_json(self.migrate(parse(body)?)?),
            Command::Mask => to_json(self.mask(parse(body)?)?),
            Command::Segment => to_json(self.segment(parse(body)?)?),
            Command::Render => to_json(self.render(parse(body)?)?),
            Command::Measure => to_json(self.measure(parse(body)?)?),
            Command::Compare => to_json(self.compare(parse(body)?)?),
            Command::Save => to_json(self.save(parse(body)?)?),
            Command::Label => to_json(self.label(parse(body)?)?),
            Command::Export => to_json(self.export(parse(body)?)?),
            Command::ReviewLink => to_json(self.review_link(parse(body)?)?),
        }
    }

    pub fn open(&self, request: OpenRequest) -> Result<DescribeResult> {
        let store = match Store::open(&request.document) {
            Ok(store) => {
                let manifest = store.read()?;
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
                match (request.relink, request.source) {
                    (true, Some(source)) => {
                        let locator = canonical_source(&source)?;
                        require_source_outside_managed_paths(store.root(), &locator)?;
                        store.relink(locator)?;
                    }
                    (true, None) => {
                        return Err(Error::new(
                            "invalid_request",
                            "Relinking requires the source path",
                        )
                        .field("source"));
                    }
                    (false, Some(source)) => {
                        if canonical_source(&source)? != manifest.source.locator {
                            return Err(Error::new(
                                "relink_required",
                                "Set relink to true to change the stored source locator",
                            )
                            .field("source"));
                        }
                    }
                    (false, None) => {}
                }
                store.verify_source()?;
                store
            }
            Err(error) if error.code == "document_not_found" && !request.relink => {
                let source = request.source.ok_or(error)?;
                let locator = canonical_source(&source)?;
                if let Ok(document) = request.document.canonicalize() {
                    require_source_outside_managed_paths(&document, &locator)?;
                }
                let bytes = read_source(&locator)?;
                let decoded =
                    quanta_io::decode(&bytes, request.plane, request.interpretation.as_deref())?;
                let identity = SourceIdentity {
                    digest: sha256(&bytes),
                    plane: decoded.info.plane,
                    interpretation: decoded.info.interpretation.clone(),
                };
                let mut recipe = Recipe::new(identity.clone());
                recipe
                    .dependencies
                    .extend(source_profile_digests(&decoded.info).map(str::to_owned));
                let source = Source {
                    identity,
                    locator,
                    interpretation_override: request.interpretation,
                    metadata: to_json(decoded.info)?,
                };
                Store::create(&request.document, source, recipe)?
            }
            Err(error) => return Err(error),
        };
        describe_store(&store, None, None)
    }

    pub fn describe(&self, request: DescribeRequest) -> Result<DescribeResult> {
        let store = Store::open(&request.document)?;
        let operation = match request.operation.as_deref() {
            Some(kind) => Some((kind, request.version.unwrap_or(1))),
            None if request.version.is_some() => {
                return Err(Error::new(
                    "invalid_request",
                    "An operation type is required with a version",
                )
                .field("operation"));
            }
            None => None,
        };
        describe_store(&store, request.revision.as_deref(), operation)
    }

    pub fn apply(&self, request: ApplyRequest) -> Result<RevisionResult> {
        let store = Store::open(&request.document)?;
        store.verify_source()?;
        let manifest = store.read()?;
        let recipe = &manifest.revision(&request.base_revision)?.recipe;
        if recipe.renderer_version != RENDERER_VERSION && legacy::available(recipe) {
            return Err(Error::new(
                "migration_required",
                "Create a candidate with the active renderer before editing this historical revision",
            )
            .field("base_revision")
            .detail("revision", request.base_revision)
            .detail("required_renderer_version", recipe.renderer_version.as_str()));
        }
        recipe.require_renderer()?;
        let mut edits = request.edits;
        retouch::resolve_edit_frames(&manifest, &request.base_revision, &mut edits)?;
        let revision = store.apply_checked(
            &request.base_revision,
            &edits,
            quanta_render::validate_geometry,
        )?;
        Ok(revision_result(&store, revision))
    }

    pub fn migrate(&self, request: MigrateRequest) -> Result<MigrateResult> {
        let store = Store::open(&request.document)?;
        store.verify_source()?;
        let (revision, report) =
            store.with_migration(&request.base_revision, |manifest, candidate| {
                quanta_render::validate_geometry(&candidate.recipe)?;
                migration::report(&store, manifest, &request.base_revision, candidate)
            })?;
        Ok(MigrateResult {
            document: store.root().to_path_buf(),
            revision,
            report,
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
        let store = Store::open(&request.document)?;
        let document = store.root().to_path_buf();
        store.verify_source()?;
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
        let store = Store::open(&request.document)?;
        let document = store.root().to_path_buf();
        let manifest = store.read()?;
        let rendered = legacy::render_revision(
            &store,
            &manifest,
            &request.revision,
            &request.settings,
            None,
        )?;
        let pixels = artifacts::pixels(&document, &rendered)?;
        let preview = artifacts::output_preview(
            &document,
            &rendered.frame,
            &rendered.pixels,
            request.settings.profile,
        )?;
        persist_frame(&store, &rendered.frame, &request.settings)?;
        if let Some(preview) = &preview
            && request.settings.region.is_none()
            && request.settings.overlay.is_none()
            && request.settings.coverage.is_none()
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
            frame: rendered.frame,
            settings: rendered.settings,
            pixel_digest: rendered.pixel_digest,
            pixels,
            preview,
        })
    }

    pub fn measure(&self, mut request: MeasureRequest) -> Result<MeasureResult> {
        match request.measurement.stage {
            MeasureStage::Working => request.settings.profile = OutputProfile::Working,
            MeasureStage::Output if request.settings.profile == OutputProfile::Working => {
                return Err(Error::new(
                    "invalid_request",
                    "Output measurements require an output profile",
                )
                .field("profile"));
            }
            _ => {}
        }
        let store = Store::open(&request.document)?;
        let document = store.root().to_path_buf();
        let manifest = store.read()?;
        if !manifest
            .revision(&request.revision)?
            .recipe
            .renderer_available()
        {
            let result = legacy::measure(&store, &manifest, &request)?;
            persist_frame(&store, &result.frame, &request.settings)?;
            return Ok(result);
        }
        let context = RenderContext::load(
            &store,
            &manifest,
            &[&request.revision],
            &request.settings,
            request.measurement.mask.as_deref(),
        )?;
        let rendered = context.render(&manifest, &request.revision, &request.settings)?;
        let measurement = quanta_render::measure(
            &context.decoded,
            &rendered,
            &request.measurement,
            context.resources(&manifest),
        )?;
        persist_frame(&store, &rendered.frame, &request.settings)?;
        Ok(MeasureResult {
            document,
            revision: request.revision,
            frame: rendered.frame,
            settings: rendered.settings,
            measurement,
        })
    }
}

fn parse<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_path_to_error::deserialize(value).map_err(|error| {
        let path = error.path().to_string();
        let message = error.inner().to_string();
        let field = if path == "." {
            message
                .strip_prefix("missing field `")
                .or_else(|| message.strip_prefix("unknown field `"))
                .and_then(|message| message.split('`').next())
                .unwrap_or("request")
        } else {
            &path
        };
        Error::new("invalid_request", &message).field(field)
    })
}

fn to_json(value: impl Serialize) -> Result<Value> {
    serde_json::to_value(value)
        .map_err(|error| Error::new("serialization_error", error.to_string()))
}

fn canonical_source(path: &Path) -> Result<PathBuf> {
    path.canonicalize()
        .map_err(|error| source_io_error(error, path))
}

fn open_interpretation_error(field: &str) -> Error {
    Error::new(
        "invalid_request",
        "A reopened document uses the interpretation and plane recorded at creation",
    )
    .field(field)
}

fn require_source_outside_managed_paths(document: &Path, locator: &Path) -> Result<()> {
    if is_managed_path(document, locator) {
        return Err(Error::new(
            "invalid_source",
            "The source overlaps files managed by the document store",
        )
        .field("source")
        .detail("locator", locator.display().to_string()));
    }
    Ok(())
}

fn is_managed_path(document: &Path, path: &Path) -> bool {
    path.strip_prefix(document)
        .ok()
        .and_then(|relative| relative.components().next())
        .and_then(|component| component.as_os_str().to_str())
        .is_some_and(|name| {
            [".lock", "manifest.json", "blobs", "cache"]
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

fn read_source(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| source_io_error(error, path))
}

fn source_io_error(error: std::io::Error, path: &Path) -> Error {
    let code = if error.kind() == std::io::ErrorKind::NotFound {
        "source_not_found"
    } else {
        "io_error"
    };
    Error::new(code, error.to_string())
        .field("source")
        .detail("locator", path.display().to_string())
}

fn source_profile_digests(info: &quanta_io::ImageInfo) -> impl Iterator<Item = &str> {
    info.icc_digest
        .as_deref()
        .into_iter()
        .chain(info.raw.as_ref().map(|raw| raw.profile_digest.as_str()))
}

fn describe_store(
    store: &Store,
    revision: Option<&str>,
    operation: Option<(&str, u32)>,
) -> Result<DescribeResult> {
    let manifest = store.read()?;
    let revision = manifest
        .revision(revision.unwrap_or(&manifest.head))?
        .clone();
    let renderer = revision.recipe.renderer_version.as_str();
    let builtin = revision.recipe.renderer_available();
    let catalog_renderer = if builtin {
        renderer
    } else {
        LEGACY_RENDERER_VERSION
    };
    let qualify = |mut schema: quanta_core::OperationSchema| {
        if !builtin {
            schema.signal_contracts.clear();
        }
        schema
    };
    let operations = available_operations_for_renderer(
        manifest.source.identity.interpretation.domain,
        catalog_renderer,
    )?
    .into_iter()
    .filter(|schema| legacy::supports_operation(&revision.recipe, schema))
    .map(qualify)
    .collect();
    let operation = operation
        .map(|(kind, version)| {
            let schema = operation_schema_for_renderer(kind, version, catalog_renderer)?;
            if !legacy::supports_operation(&revision.recipe, &schema) {
                return Err(Error::new(
                    "unsupported_operation",
                    "Operation is unavailable in the recorded renderer",
                )
                .field("operation")
                .detail("type", kind)
                .detail("required_renderer_version", renderer));
            }
            Ok(qualify(schema))
        })
        .transpose()?;
    let (models, model_discovery_error) = segment::discover_models();
    let resolved_plan = revision
        .recipe
        .renderer_available()
        .then(|| manifest.resolve_plan(&revision.recipe))
        .transpose()?;
    Ok(DescribeResult {
        document: store.root().to_path_buf(),
        manifest_version: manifest.version,
        operations,
        renderer_version: revision.recipe.renderer_version.clone(),
        renderer_available: legacy::available(&revision.recipe),
        resolved_plan,
        revision,
        source: manifest.source,
        head: manifest.head,
        revisions: manifest.revisions,
        masks: manifest.masks,
        inferences: manifest.inferences,
        operation,
        models,
        model_discovery_error,
        codec_support: quanta_io::codec_support(),
        lens_calibrations: quanta_core::available_lens_calibrations(),
    })
}

fn revision_result(store: &Store, revision: Revision) -> RevisionResult {
    RevisionResult {
        document: store.root().to_path_buf(),
        revision,
    }
}

fn persist_frame(store: &Store, frame: &Frame, settings: &RenderSpec) -> Result<()> {
    store.transact(|manifest| record_frame(manifest, frame, settings))
}

fn record_frame(manifest: &mut Manifest, frame: &Frame, settings: &RenderSpec) -> Result<()> {
    manifest.revision(&frame.revision)?;
    if let Some(existing) = manifest.frames.get(&frame.id) {
        if existing != frame {
            return Err(Error::new(
                "frame_mismatch",
                "Frame identity conflicts with a retained frame",
            )
            .field("frame")
            .detail("frame", frame.id.as_str()));
        }
    } else {
        manifest.frames.insert(frame.id.clone(), frame.clone());
    }
    if !manifest.frame_settings.contains_key(&frame.id) {
        manifest
            .frame_settings
            .insert(frame.id.clone(), to_json(settings)?);
    }
    Ok(())
}

struct RenderContext {
    decoded: DecodedImage,
    rasters: BTreeMap<String, Vec<f32>>,
    recipes: BTreeMap<String, Recipe>,
}

impl RenderContext {
    fn load(
        store: &Store,
        manifest: &Manifest,
        revisions: &[&str],
        settings: &RenderSpec,
        extra_mask: Option<&str>,
    ) -> Result<Self> {
        let mut dependencies = RenderDependencies {
            store,
            manifest,
            rasters: BTreeMap::new(),
            visited_masks: BTreeSet::new(),
            recipes: BTreeMap::new(),
        };
        for revision in revisions {
            dependencies.add_revision(revision)?;
        }
        for mask in [
            settings.overlay.as_deref(),
            settings.coverage.as_deref(),
            extra_mask,
        ]
        .into_iter()
        .flatten()
        {
            dependencies.add_mask(mask)?;
        }
        let bytes = read_source(&manifest.source.locator)?;
        store.verify_source_bytes(&bytes)?;
        let decoded = quanta_io::decode(
            &bytes,
            Some(manifest.source.identity.plane),
            manifest.source.interpretation_override.as_deref(),
        )?;
        let identity = &manifest.source.identity;
        if decoded.info.interpretation != identity.interpretation
            || decoded.info.plane != identity.plane
            || source_profile_digests(&decoded.info).any(|digest| {
                dependencies
                    .recipes
                    .values()
                    .any(|recipe| !recipe.dependencies.contains(digest))
            })
        {
            return Err(Error::new(
                "decoder_mismatch",
                "The active decoder does not reproduce the recorded interpretation",
            )
            .field("source")
            .detail("required_decoder", identity.interpretation.decoder.as_str())
            .detail(
                "active_decoder",
                decoded.info.interpretation.decoder.as_str(),
            ));
        }
        Ok(Self {
            decoded,
            rasters: dependencies.rasters,
            recipes: dependencies.recipes,
        })
    }

    fn resources<'a>(&'a self, manifest: &'a Manifest) -> MaskResources<'a> {
        MaskResources {
            masks: &manifest.masks,
            rasters: &self.rasters,
            recipes: &self.recipes,
        }
    }

    fn render(
        &self,
        manifest: &Manifest,
        revision: &str,
        settings: &RenderSpec,
    ) -> Result<Rendered> {
        quanta_render::render(
            &self.decoded,
            &manifest.revision(revision)?.recipe,
            revision,
            settings,
            self.resources(manifest),
        )
    }
}

struct RenderDependencies<'a> {
    store: &'a Store,
    manifest: &'a Manifest,
    rasters: BTreeMap<String, Vec<f32>>,
    visited_masks: BTreeSet<String>,
    recipes: BTreeMap<String, Recipe>,
}

impl RenderDependencies<'_> {
    fn add_revision(&mut self, id: &str) -> Result<()> {
        if self.recipes.contains_key(id) {
            return Ok(());
        }
        let revision = self.manifest.revision(id)?;
        revision.recipe.require_renderer()?;
        self.recipes.insert(id.to_owned(), revision.recipe.clone());
        for node in &revision.recipe.operations {
            for mask in operation_masks(node) {
                self.add_mask(mask)?;
            }
            if let Some(sample) = quanta_core::retouch_sample_revision(node) {
                self.add_revision(sample).map_err(|error| {
                    error
                        .field("params.sample_revision")
                        .node(&node.id)
                        .detail("revision", sample)
                })?;
            }
        }
        Ok(())
    }

    fn add_mask(&mut self, id: &str) -> Result<()> {
        if !self.visited_masks.insert(id.to_owned()) {
            return Ok(());
        }
        match &self.manifest.mask(id)?.kind {
            MaskKind::Combine { left, right, .. } => {
                self.add_mask(left)?;
                self.add_mask(right)?;
            }
            MaskKind::LuminanceRange {
                upstream_revision, ..
            } => {
                self.add_revision(upstream_revision)?;
            }
            MaskKind::Raster {
                digest,
                width,
                height,
            } => {
                if !self.rasters.contains_key(digest) {
                    let bytes = self.store.read_blob(digest)?;
                    if (*width as usize).checked_mul(*height as usize) != Some(bytes.len()) {
                        return Err(Error::new(
                            "invalid_mask",
                            "Stored raster coverage does not match its recorded dimensions",
                        )
                        .field("mask")
                        .detail("mask_id", id));
                    }
                    let coverage = bytes
                        .into_iter()
                        .map(|value| f32::from(value) / 255.0)
                        .collect();
                    self.rasters.insert(digest.clone(), coverage);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn validate_mask_geometry(manifest: &Manifest, frame: &Frame, kind: &MaskKind) -> Result<()> {
    match kind {
        MaskKind::Combine { left, right, .. } => {
            for (field, id) in [("geometry.left", left), ("geometry.right", right)] {
                let mask = manifest.mask(id).map_err(|error| error.field(field))?;
                if mask.source_fingerprint != frame.source_fingerprint {
                    return Err(Error::new(
                        "mask_source_mismatch",
                        "Mask belongs to another source",
                    )
                    .field(field)
                    .detail("mask_id", id.as_str()));
                }
            }
        }
        MaskKind::LuminanceRange {
            upstream_revision, ..
        } => {
            manifest
                .revision(upstream_revision)
                .map_err(|error| error.field("geometry.upstream_revision"))?;
        }
        MaskKind::Raster { .. } => {
            return Err(Error::new(
                "invalid_request",
                "Raster coverage is materialized by segment",
            )
            .field("geometry.type"));
        }
        _ => {}
    }
    Ok(())
}
