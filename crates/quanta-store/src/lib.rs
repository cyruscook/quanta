//! Local document manifests and content-addressed dependencies.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
#[cfg(feature = "native")]
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
};

pub use quanta_core::Source;
#[cfg(feature = "native")]
use quanta_core::sha256;
use quanta_core::{
    Edit, Error, Frame, Mask, MaskKind, Node, PlanStepKind, RENDERER_VERSION, Recipe, ResolvedPlan,
    Result, Revision, operation_mask_references,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod catalog;
#[cfg(feature = "native")]
mod files;
mod grade;
pub mod portable;
mod relative_depth;
mod repair_patch;
mod review;
#[cfg(feature = "native")]
mod snapshot;

pub use catalog::{CAS_MANIFEST_VERSION, SourceStorage};
pub use review::{
    Review, ReviewComment, ReviewItem, ReviewItemRequest, ReviewRecord, ReviewSubmission,
};
#[cfg(feature = "native")]
pub use snapshot::Verification;

const MANIFEST_FILE: &str = "manifest.json";
const MAX_ROOT_BYTES: u64 = 4 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Manifest {
    pub version: u32,
    pub project_id: String,
    pub source: Source,
    #[serde(skip)]
    pub source_storage: SourceStorage,
    pub head: String,
    pub revisions: BTreeMap<String, Revision>,
    #[serde(default)]
    pub masks: BTreeMap<String, Mask>,
    #[serde(default)]
    pub frames: BTreeMap<String, Frame>,
    #[serde(default)]
    pub frame_settings: BTreeMap<String, Value>,
    #[serde(default)]
    pub inferences: BTreeMap<String, InferenceRecord>,
    #[serde(skip)]
    pub(crate) grade_luts: grade::Luts,
    #[serde(skip)]
    pub(crate) repair_patches: repair_patch::Patches,
    #[serde(skip)]
    pub(crate) relative_depth_maps: relative_depth::Maps,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reviews: BTreeMap<String, Review>,
}

impl Manifest {
    fn create_with_storage(
        project_id: String,
        source: Source,
        length: u64,
        observed: &str,
        mut recipe: Recipe,
        mut storage: SourceStorage,
    ) -> Result<Self> {
        if !is_digest(&project_id) {
            return Err(
                Error::new("invalid_digest", "Expected a lowercase SHA-256 project ID")
                    .field("project_id"),
            );
        }
        if recipe.source != source.identity {
            return Err(Error::new(
                "invalid_source",
                "Recipe source differs from document source",
            )
            .field("source"));
        }
        if observed != source.identity.digest {
            return Err(Error::new(
                "source_digest_mismatch",
                "Source bytes differ from the recorded digest",
            )
            .field("source")
            .detail("expected_digest", source.identity.digest.as_str())
            .detail("observed_digest", observed));
        }
        if recipe.renderer_available() {
            recipe.normalize()?;
        }
        let revision = Revision::new(None, recipe);
        if let SourceStorage::Managed { byte_length, .. } = &mut storage {
            *byte_length = Some(length);
        }
        Ok(Self {
            version: CAS_MANIFEST_VERSION,
            project_id,
            source,
            source_storage: storage,
            head: revision.id.clone(),
            revisions: BTreeMap::from([(revision.id.clone(), revision)]),
            masks: BTreeMap::new(),
            frames: BTreeMap::new(),
            frame_settings: BTreeMap::new(),
            inferences: BTreeMap::new(),
            grade_luts: Default::default(),
            repair_patches: Default::default(),
            relative_depth_maps: Default::default(),
            reviews: BTreeMap::new(),
        })
    }

    pub fn apply_checked_with<T>(
        &mut self,
        base: &str,
        edits: &[Edit],
        validate: impl FnOnce(&Manifest, &Recipe) -> Result<T>,
    ) -> Result<(Revision, T)> {
        let revision = self.candidate(base, edits)?;
        let diagnostics = validate(self, &revision.recipe)?;
        let revision = self
            .revisions
            .entry(revision.id.clone())
            .or_insert(revision)
            .clone();
        Ok((revision, diagnostics))
    }

    pub fn save(&mut self, revision: &str, expected_head: &str) -> Result<Revision> {
        if self.head != expected_head {
            return Err(Error::new("head_conflict", "Document head changed")
                .field("expected_head")
                .detail("expected_head", expected_head)
                .detail("observed_head", self.head.as_str()));
        }
        let revision = self.revision(revision)?.clone();
        self.head = revision.id.clone();
        Ok(revision)
    }

    pub fn revision(&self, id: &str) -> Result<&Revision> {
        self.revisions.get(id).ok_or_else(|| revision_not_found(id))
    }

    /// Resolve edits against this snapshot without publishing the candidate.
    pub fn candidate(&self, base: &str, edits: &[Edit]) -> Result<Revision> {
        let base = self.revision(base)?;
        let mut recipe = base.recipe.patch(edits)?;
        let prior_mask_dependencies = self.operation_dependencies(&base.recipe)?;
        recipe
            .dependencies
            .retain(|dependency| !prior_mask_dependencies.contains(dependency));
        recipe
            .dependencies
            .extend(self.operation_dependencies(&recipe)?);
        Ok(Revision::new(Some(base.id.clone()), recipe))
    }

    pub fn mask(&self, id: &str) -> Result<&Mask> {
        self.masks.get(id).ok_or_else(|| {
            Error::new("mask_not_found", "Mask is unavailable in this document")
                .field("mask")
                .detail("mask", id)
        })
    }

    pub fn frame(&self, id: &str) -> Result<&Frame> {
        self.frames.get(id).ok_or_else(|| {
            Error::new("frame_mismatch", "Frame is unavailable in this document")
                .field("frame")
                .detail("frame", id)
        })
    }

    /// Resolve the execution plan against this document's retained masks and revisions.
    pub fn resolve_plan(&self, recipe: &Recipe) -> Result<ResolvedPlan> {
        let mut plan = recipe.resolve_plan()?;
        for step in &mut plan.steps {
            if let PlanStepKind::Operation { node, .. } = &step.kind {
                let deps = self.node_dependencies(recipe, node)?;
                step.dependencies.extend(deps.pins);
                step.dependencies.extend(deps.revisions);
            }
        }
        Ok(plan)
    }

    fn operation_dependencies(&self, recipe: &Recipe) -> Result<BTreeSet<String>> {
        let mut dependencies = BTreeSet::new();
        for node in &recipe.operations {
            dependencies.extend(self.node_dependencies(recipe, node)?.pins);
        }
        Ok(dependencies)
    }

    fn node_dependencies(&self, recipe: &Recipe, node: &Node) -> Result<NodeDependencies> {
        if node.kind == "demosaic" && !self.source.metadata["raw"]["layout"]["bayer"].is_array() {
            return Err(Error::new(
                "unsupported_operation",
                "Demosaic requires a Bayer RAW source",
            )
            .field("type")
            .node(&node.id));
        }
        let mut dependencies = NodeDependencies::default();
        if let Some(digest) = quanta_core::adaptive_grade_lut(node) {
            if self.grade_lut(digest).is_none() {
                return Err(grade::lut_missing(digest).node(&node.id));
            }
            dependencies.pins.insert(digest.into());
        }
        if let Some(digest) = quanta_core::repair_patch_digest(node) {
            self.validate_repair_patch(recipe, node, digest)?;
            dependencies.pins.insert(digest.into());
        }
        if quanta_core::tiled_pixel_operation(&node.kind) {
            self.validate_style_patches(recipe, node)?;
            dependencies
                .pins
                .extend(quanta_core::style_patch_digests(node).map(str::to_owned));
        }
        for (field, mask) in operation_mask_references(node) {
            self.add_mask_dependencies(recipe, mask, &mut dependencies)
                .map_err(|error| error.field(field).node(&node.id))?;
        }
        if let Some(id) = quanta_core::retouch_sample_revision(node) {
            let field = "params.sample_revision";
            let dependency = self
                .retained_dependency(recipe, id, field)
                .map_err(|error| error.node(&node.id))?;
            dependencies.pins.insert(dependency.recipe_digest.clone());
            dependencies.revisions.insert(id.into());
        }
        Ok(dependencies)
    }

    fn validate_style_patches(&self, recipe: &Recipe, node: &Node) -> Result<()> {
        quanta_core::validate_style_patches(recipe, node, |digest| {
            let bytes = self.repair_patch(digest).ok_or_else(|| {
                repair_patch::patch_missing(digest)
                    .field("params.patches")
                    .node(&node.id)
            })?;
            quanta_core::RepairPatch::parse(bytes)
        })
    }

    fn validate_repair_patch(&self, recipe: &Recipe, node: &Node, digest: &str) -> Result<()> {
        let bytes = self
            .repair_patch(digest)
            .ok_or_else(|| repair_patch::patch_missing(digest).node(&node.id))?;
        let patch = quanta_core::RepairPatch::parse(bytes)?;
        let source = &recipe.source.interpretation;
        if !patch.region.fits(source.width, source.height) {
            return Err(
                Error::new("invalid_artifact", "Repair patch exceeds the source grid")
                    .node(&node.id),
            );
        }
        if patch.input_key != quanta_core::repair_input_key(recipe, Some(&node.id))? {
            return Err(Error::new(
                "stale_repair_patch",
                "Upstream pixels changed; regenerate this repair candidate",
            )
            .field("params.patch")
            .node(&node.id));
        }
        Ok(())
    }

    fn retained_dependency(&self, recipe: &Recipe, id: &str, field: &str) -> Result<&Revision> {
        let dependency = self.revision(id).map_err(|error| error.field(field))?;
        if dependency.recipe.source != recipe.source {
            return Err(Error::new(
                "source_mismatch",
                "The retained revision belongs to a different source",
            )
            .field(field)
            .detail("revision", id));
        }
        dependency
            .recipe
            .require_renderer()
            .map_err(|error| error.field(field).detail("revision", id))?;
        Ok(dependency)
    }

    fn add_mask_dependencies(
        &self,
        recipe: &Recipe,
        id: &str,
        dependencies: &mut NodeDependencies,
    ) -> Result<()> {
        let fingerprint = recipe.source.fingerprint();
        let mut pending = vec![id];
        let mut visited = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            let mask = self.mask(id)?;
            if mask.source_fingerprint != fingerprint {
                return Err(
                    Error::new("frame_mismatch", "Mask belongs to a different source")
                        .field("mask")
                        .detail("mask", id),
                );
            }
            dependencies.pins.insert(id.into());
            pending.extend(mask.kind.child_masks().map(|(_, child)| child));
            if let MaskKind::Raster { digest, .. } | MaskKind::RelativeDepthRange { digest, .. } =
                &mask.kind
            {
                dependencies.pins.insert(digest.clone());
            }
            if let Some(upstream) = mask.kind.upstream_revision() {
                let revision = self
                    .retained_dependency(recipe, upstream, "mask")
                    .map_err(|error| error.detail("mask", id))?;
                dependencies.revisions.insert(upstream.to_owned());
                if recipe.renderer_version == RENDERER_VERSION {
                    dependencies.pins.insert(revision.recipe_digest.clone());
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct NodeDependencies {
    pins: BTreeSet<String>,
    revisions: BTreeSet<String>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
pub struct InferenceRecord {
    pub request_digest: String,
    pub mask_ids: Vec<String>,
    pub metadata: Value,
}

#[cfg(feature = "native")]
#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
    authorized_source: Option<PathBuf>,
}

#[cfg(feature = "native")]
impl Store {
    /// Opens the manifest without requiring the original bytes or renderer to be available.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        Self::open_snapshot(root).map(|(store, _)| store)
    }

    pub fn open_snapshot(root: impl AsRef<Path>) -> Result<(Self, Manifest)> {
        let root = root.as_ref();
        let canonical_root = root
            .canonicalize()
            .map_err(|error| manifest_io_error(error, root))?;
        let store = Self {
            root: canonical_root,
            authorized_source: None,
        };
        let manifest = store.read()?;
        Ok((store, manifest))
    }

    pub fn create(
        root: impl AsRef<Path>,
        source: Source,
        source_bytes: &[u8],
        recipe: Recipe,
    ) -> Result<Self> {
        Self::create_with_storage(root, source, source_bytes, recipe, SourceStorage::default())
    }

    pub fn create_with_storage(
        root: impl AsRef<Path>,
        source: Source,
        source_bytes: &[u8],
        recipe: Recipe,
        storage: SourceStorage,
    ) -> Result<Self> {
        let root = root.as_ref();
        let observed = sha256(source_bytes);
        let mut manifest = Manifest::create_with_storage(
            new_id("project")?,
            source,
            source_bytes.len() as u64,
            &observed,
            recipe,
            storage,
        )?;
        let mut store = Self::new_destination(root)?;
        let _lock = store.lock()?;
        match store.read() {
            Ok(_) => {
                return Err(Error::new("document_exists", "Document already exists")
                    .field("document")
                    .detail("document", path_value(&store.root)));
            }
            Err(error) if error.code == "document_not_found" => {}
            Err(error) => return Err(error),
        }
        match &mut manifest.source_storage {
            SourceStorage::Managed { .. } => store.write_blob(&observed, source_bytes)?,
            SourceStorage::Linked { locator } => {
                store = store.authorize_linked_source(locator.as_path())?;
                *locator = store
                    .authorized_source
                    .clone()
                    .expect("source is authorized");
                store.verify_source_from(&manifest)?;
            }
        }
        store.write_manifest(&manifest, 1, None)?;
        Ok(store)
    }

    fn new_destination(root: &Path) -> Result<Self> {
        fs::create_dir_all(root).map_err(|error| store_io_error(error, root))?;
        Ok(Self {
            root: root
                .canonicalize()
                .map_err(|error| store_io_error(error, root))?,
            authorized_source: None,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn read(&self) -> Result<Manifest> {
        self.read_snapshot().map(|(manifest, _)| manifest)
    }

    fn read_snapshot(&self) -> Result<(Manifest, catalog::Publication)> {
        let path = self.root.join(MANIFEST_FILE);
        let file = files::open_safe(&self.root, &path, false)
            .map_err(|error| manifest_io_error(error, &path))?;
        let length = files::checked_length(&file, MAX_ROOT_BYTES, &path)?;
        let mut bytes = Vec::with_capacity(length as usize);
        file.take(MAX_ROOT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| manifest_io_error(error, &path))?;
        catalog::read(&bytes, &path, &mut |digest, limit| {
            let path = files::object_path(self.root(), digest)?;
            files::read_blob(self.root(), &path, digest, limit)
        })
    }

    pub fn review_link_identity(&self, revision: Option<&str>) -> Result<String> {
        let manifest = self.read()?;
        if let Some(revision) = revision {
            if !is_digest(revision) {
                return Err(
                    Error::new("invalid_request", "Expected a full retained revision ID")
                        .field("revision"),
                );
            }
            manifest.revision(revision)?;
        }
        Ok(manifest.project_id)
    }

    /// Runs a transaction under the document's cross-process writer lock.
    /// An error from the callback leaves the previous manifest visible.
    pub fn transact<T>(&self, update: impl FnOnce(&mut Manifest) -> Result<T>) -> Result<T> {
        let _lock = self.lock()?;
        let (before, publication) = self.read_snapshot()?;
        let mut after = before.clone();
        let result = update(&mut after)?;
        if before != after {
            let generation = publication
                .generation
                .checked_add(1)
                .ok_or_else(|| Error::new("store_io", "Document generation is exhausted"))?;
            self.write_manifest(&after, generation, Some((&before, publication)))?;
        }
        Ok(result)
    }

    pub fn apply(&self, base: &str, edits: &[Edit]) -> Result<Revision> {
        self.apply_checked(base, edits, |_| Ok(()))
    }

    pub fn apply_checked(
        &self,
        base: &str,
        edits: &[Edit],
        validate: impl FnOnce(&Recipe) -> Result<()>,
    ) -> Result<Revision> {
        self.apply_checked_with(base, edits, |_, recipe| validate(recipe))
            .map(|(revision, ())| revision)
    }

    /// Returns candidate diagnostics computed with the same retained revisions used to validate it.
    pub fn apply_checked_with<T>(
        &self,
        base: &str,
        edits: &[Edit],
        validate: impl FnOnce(&Manifest, &Recipe) -> Result<T>,
    ) -> Result<(Revision, T)> {
        self.transact(|manifest| manifest.apply_checked_with(base, edits, validate))
    }

    pub fn save(&self, revision: &str, expected_head: &str) -> Result<Revision> {
        self.transact(|manifest| manifest.save(revision, expected_head))
    }

    pub fn set_revision_label(&self, revision: &str, label: &str) -> Result<Revision> {
        self.transact(|manifest| {
            let revision = manifest
                .revisions
                .get_mut(revision)
                .ok_or_else(|| revision_not_found(revision))?;
            let label = label.trim();
            revision.label = (!label.is_empty()).then(|| label.to_owned());
            Ok(revision.clone())
        })
    }

    /// Commits the blob before a transaction can publish any reference to it.
    pub fn put_blob(&self, bytes: &[u8]) -> Result<String> {
        let digest = sha256(bytes);
        self.write_blob(&digest, bytes)?;
        Ok(digest)
    }

    fn write_blob(&self, digest: &str, bytes: &[u8]) -> Result<()> {
        let path = self.blob_path(digest)?;
        if bytes.len() as u64 > files::MAX_PAYLOAD {
            return Err(Error::new(
                "object_too_large",
                "Dependency blob exceeds the supported size",
            )
            .detail("digest", digest)
            .detail("limit", files::MAX_PAYLOAD));
        }
        files::put_blob(&self.root, &path, digest, |file| {
            file.write_all(bytes)
                .map_err(|error| store_io_error(error, &path))
        })
    }

    pub fn authorize_linked_source(&self, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let canonical = path
            .canonicalize()
            .map_err(|error| source_io_error(error, path))?;
        if canonical.starts_with(&self.root) {
            return Err(Error::new(
                "invalid_source",
                "Linked source must be outside the document",
            )
            .field("source")
            .detail("locator", path_value(&canonical)));
        }
        let mut store = self.clone();
        store.authorized_source = Some(canonical);
        Ok(store)
    }

    pub fn read_source(&self, source: &Source) -> Result<Vec<u8>> {
        let manifest = self.read()?;
        if &manifest.source != source {
            return Err(Error::new("source_mismatch", "Document source changed").field("source"));
        }
        self.read_source_from(&manifest)
    }

    pub fn read_source_from(&self, manifest: &Manifest) -> Result<Vec<u8>> {
        self.read_source_limited_from(manifest, files::MAX_PAYLOAD)
    }

    pub fn read_source_limited_from(&self, manifest: &Manifest, max_bytes: u64) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.transfer_source(manifest, max_bytes, &mut bytes)?;
        Ok(bytes)
    }

    pub fn verify_source_from(&self, manifest: &Manifest) -> Result<u64> {
        self.transfer_source(manifest, files::MAX_PAYLOAD, io::sink())
    }

    pub fn source_length_from(&self, manifest: &Manifest) -> Result<u64> {
        let (path, file) = self.open_source_from(manifest)?;
        file.metadata()
            .map(|metadata| metadata.len())
            .map_err(|error| store_io_error(error, &path).field("source"))
    }

    fn open_source_from(&self, manifest: &Manifest) -> Result<(PathBuf, File)> {
        let path = self.source_path_from(manifest)?;
        let file = if matches!(manifest.source_storage, SourceStorage::Linked { .. }) {
            open_linked_source(&path)?
        } else {
            files::open_blob(&self.root, &path, &manifest.source.identity.digest)
                .map_err(|error| error.field("source"))?
        };
        Ok((path, file))
    }

    fn transfer_source(
        &self,
        manifest: &Manifest,
        max_bytes: u64,
        writer: impl Write,
    ) -> Result<u64> {
        let (path, file) = self.open_source_from(manifest)?;
        let digest = &manifest.source.identity.digest;
        let linked = matches!(manifest.source_storage, SourceStorage::Linked { .. });
        let length = files::transfer_verified(
            file,
            digest,
            files::MAX_PAYLOAD.min(max_bytes),
            &path,
            writer,
        )
        .map_err(|error| {
            if linked && error.code == "blob_digest_mismatch" {
                Error::new(
                    "source_digest_mismatch",
                    "Source bytes differ from the original",
                )
                .field("source")
                .detail("expected_digest", digest.as_str())
                .detail("observed_digest", error.details["observed_digest"].clone())
                .detail("locator", path_value(&path))
            } else {
                error.field("source")
            }
        })?;
        if let SourceStorage::Managed {
            byte_length: Some(expected),
            ..
        } = &manifest.source_storage
            && *expected != length
        {
            return Err(Error::new(
                "invalid_source",
                "Managed source length differs from its descriptor",
            )
            .field("source")
            .detail("expected_length", *expected)
            .detail("observed_length", length));
        }
        Ok(length)
    }

    pub fn source_path(&self, source: &Source) -> Result<PathBuf> {
        let manifest = self.read()?;
        if &manifest.source != source {
            return Err(Error::new("source_mismatch", "Document source changed").field("source"));
        }
        self.source_path_from(&manifest)
    }

    pub fn source_path_from(&self, manifest: &Manifest) -> Result<PathBuf> {
        match &manifest.source_storage {
            SourceStorage::Managed { .. } => self.blob_path(&manifest.source.identity.digest),
            SourceStorage::Linked { locator } => self.authorized_source.clone().ok_or_else(|| {
                Error::new(
                    "source_unavailable",
                    "Linked source requires an explicitly authorized file",
                )
                .field("source")
                .detail("locator", path_value(locator))
                .detail("expected_digest", manifest.source.identity.digest.as_str())
            }),
        }
    }

    pub fn relink(&self, path: impl AsRef<Path>) -> Result<Manifest> {
        let store = self.authorize_linked_source(path)?;
        let snapshot = store.read()?;
        if !matches!(snapshot.source_storage, SourceStorage::Linked { .. }) {
            return Err(
                Error::new("invalid_request", "Only linked sources can be relinked")
                    .field("source"),
            );
        }
        store.verify_source_from(&snapshot)?;
        self.transact(|manifest| {
            require_same_source(manifest, &snapshot)?;
            manifest.source_storage = SourceStorage::Linked {
                locator: store.source_path_from(&snapshot)?,
            };
            Ok(manifest.clone())
        })
    }

    pub fn guard_source<T>(
        &self,
        admitted: &Manifest,
        publish: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let _lock = self.lock()?;
        require_same_source(&self.read()?, admitted)?;
        publish()
    }

    pub fn read_raster(&self, mask: &Mask) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        catalog::transfer_raster(self, mask, &mut bytes)?;
        Ok(bytes)
    }

    pub fn read_blob(&self, digest: &str) -> Result<Vec<u8>> {
        let path = self.blob_path(digest)?;
        files::read_blob(&self.root, &path, digest, files::MAX_PAYLOAD)
    }

    fn blob_path(&self, digest: &str) -> Result<PathBuf> {
        files::object_path(&self.root, digest)
    }

    fn lock(&self) -> Result<File> {
        let path = self.root.join(".lock");
        let file = files::open_safe(&self.root, &path, true)
            .map_err(|error| store_io_error(error, &path))?;
        file.lock().map_err(|error| store_io_error(error, &path))?;
        Ok(file)
    }

    fn write_manifest(
        &self,
        manifest: &Manifest,
        generation: u64,
        prior: Option<(&Manifest, catalog::Publication)>,
    ) -> Result<()> {
        let path = self.root.join(MANIFEST_FILE);
        let bytes = catalog::write(
            manifest,
            generation,
            prior,
            &path,
            &mut |digest, bytes| {
                let path = files::object_path(self.root(), digest)?;
                files::put_blob(self.root(), &path, digest, |file| {
                    file.write_all(bytes)
                        .map_err(|error| store_io_error(error, &path))
                })
            },
            &mut |mask| catalog::verify_raster(self, mask),
        )?;
        files::publish_root(&self.root, &path, &bytes)
    }
}

#[cfg(feature = "native")]
fn require_same_source(current: &Manifest, admitted: &Manifest) -> Result<()> {
    if current.project_id == admitted.project_id
        && current.source == admitted.source
        && current.source_storage == admitted.source_storage
    {
        return Ok(());
    }
    Err(
        Error::new("source_conflict", "Document source changed after admission")
            .field("source")
            .retryable(true),
    )
}

#[cfg(feature = "native")]
fn source_io_error(error: io::Error, path: &Path) -> Error {
    let code = if error.kind() == io::ErrorKind::NotFound {
        "source_unavailable"
    } else {
        "source_io"
    };
    Error::new(code, "Linked source file could not be opened")
        .field("source")
        .detail("locator", path_value(path))
        .detail("cause", error.to_string())
}

#[cfg(all(feature = "native", unix))]
fn open_linked_source(path: &Path) -> Result<File> {
    use rustix::fs::{Mode, OFlags, open};

    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    open(path, flags, Mode::empty())
        .map(File::from)
        .map_err(|error| source_io_error(error.into(), path))
}

#[cfg(all(feature = "native", not(unix)))]
fn open_linked_source(path: &Path) -> Result<File> {
    File::open(path).map_err(|error| source_io_error(error, path))
}

fn revision_not_found(id: &str) -> Error {
    Error::new(
        "revision_not_found",
        "Revision is unavailable in this document",
    )
    .field("revision")
    .detail("revision", id)
}

#[cfg(all(feature = "native", unix))]
fn sync_directory(path: &Path) -> Result<()> {
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| store_io_error(error, path))
}

#[cfg(all(feature = "native", not(unix)))]
fn sync_directory(_path: &Path) -> Result<()> {
    Ok(())
}

fn path_value(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(feature = "native")]
fn manifest_io_error(error: io::Error, path: &Path) -> Error {
    if error.kind() == io::ErrorKind::NotFound {
        Error::new("document_not_found", "Document manifest is missing")
            .field("document")
            .detail("path", path_value(path))
    } else {
        store_io_error(error, path)
    }
}

fn invalid_manifest(error: impl std::fmt::Display, path: &Path) -> Error {
    Error::new(
        "invalid_manifest",
        format!("Invalid document manifest: {error}"),
    )
    .field("document")
    .detail("path", path_value(path))
}

#[cfg(feature = "native")]
fn store_io_error(error: io::Error, path: &Path) -> Error {
    let retryable = matches!(
        error.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
    );
    Error::new("store_io", format!("Document store I/O failed: {error}"))
        .detail("path", path_value(path))
        .retryable(retryable)
}

#[cfg(feature = "native")]
fn new_id(kind: &str) -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|error| {
        Error::new("store_io", format!("Cannot generate a {kind} ID: {error}")).field("document")
    })?;
    Ok(hex::encode(bytes))
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}
