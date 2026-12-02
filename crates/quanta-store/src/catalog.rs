use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
#[cfg(feature = "native")]
use std::{
    fs::File,
    io::{self, Write},
};

use quanta_core::{
    Error, Frame, MAX_IMAGE_PIXELS, Mask, MaskKind, Recipe, Result, Revision,
    operation_mask_references, retouch_sample_revision, sha256,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    MAX_ROOT_BYTES, Manifest, Source, grade, invalid_manifest, is_digest, relative_depth,
    repair_patch, review,
};
#[cfg(feature = "native")]
use crate::{Store, files};

pub use quanta_core::MANIFEST_VERSION as CAS_MANIFEST_VERSION;
const STORE_FORMAT: u32 = 1;
const MAX_DESCRIPTOR: u64 = 16 * 1024 * 1024;
const MAX_CATALOG: u64 = 64 * 1024 * 1024;
const MAX_PAYLOAD: u64 = isize::MAX as u64;
const MAX_ENTRIES: usize = 100_000;
const MAX_METADATA_BYTES: u64 = 256 * 1024 * 1024;

type ObjectReader<'a> = dyn FnMut(&str, u64) -> Result<Vec<u8>> + 'a;
type ObjectWriter<'a> = dyn FnMut(&str, &[u8]) -> Result<()> + 'a;

struct Budget {
    remaining: u64,
    verified: BTreeSet<String>,
}

impl Budget {
    fn new() -> Self {
        Self {
            remaining: MAX_METADATA_BYTES,
            verified: BTreeSet::new(),
        }
    }

    fn charge(&mut self, length: u64, path: &Path) -> Result<()> {
        self.remaining = self.remaining.checked_sub(length).ok_or_else(|| {
            invalid_manifest("Catalog metadata exceeds the total size limit", path)
        })?;
        Ok(())
    }

    fn write(
        &mut self,
        digest: &str,
        bytes: &[u8],
        path: &Path,
        write_object: &mut ObjectWriter,
    ) -> Result<()> {
        self.charge(bytes.len() as u64, path)?;
        if self.verified.insert(digest.to_owned()) {
            write_object(digest, bytes)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceStorage {
    Managed {
        #[serde(skip_serializing_if = "Option::is_none")]
        byte_length: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        provenance: Option<PathBuf>,
    },
    Linked {
        locator: PathBuf,
    },
}

impl Default for SourceStorage {
    fn default() -> Self {
        Self::Managed {
            byte_length: None,
            provenance: None,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Root {
    pub version: u32,
    pub project_id: String,
    pub root: String,
    pub generation: u64,
    pub store_format: u32,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    source: String,
    head: String,
    revision_index: BTreeMap<String, String>,
    mask_index: BTreeMap<String, String>,
    frame_index: BTreeMap<String, String>,
    idempotency_index: BTreeMap<String, String>,
    labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    grade_luts_v1: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    repair_patches_v1: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    relative_depth_maps_v1: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    review_index: BTreeMap<String, String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Object<T> {
    #[serde(rename = "type")]
    kind: String,
    value: T,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SourceDescriptor {
    source: Source,
    storage: SourceStorage,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RevisionDescriptor {
    id: String,
    parent: Option<String>,
    recipe: String,
    recipe_digest: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FrameDescriptor {
    frame: Frame,
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<Value>,
}

pub(crate) struct Publication {
    pub(crate) generation: u64,
    verified: BTreeSet<String>,
}

pub(crate) fn read(
    bytes: &[u8],
    path: &Path,
    read_object_bytes: &mut ObjectReader,
) -> Result<(Manifest, Publication)> {
    #[derive(Deserialize)]
    struct RootVersion {
        version: u32,
    }
    if bytes.len() as u64 > MAX_ROOT_BYTES {
        return Err(invalid_manifest(
            "Root publication exceeds the size limit",
            path,
        ));
    }
    let header: RootVersion =
        serde_json::from_slice(bytes).map_err(|error| invalid_manifest(error, path))?;
    if header.version != CAS_MANIFEST_VERSION {
        return Err(Error::new(
            "unsupported_manifest",
            "Document manifest version is unavailable",
        )
        .field("version")
        .detail("manifest_version", header.version)
        .detail("available_version", CAS_MANIFEST_VERSION));
    }
    let root: Root =
        serde_json::from_slice(bytes).map_err(|error| invalid_manifest(error, path))?;
    if root.store_format != STORE_FORMAT || !is_digest(&root.project_id) || root.generation == 0 {
        return Err(invalid_manifest("Invalid root catalog publication", path));
    }
    let mut budget = Budget::new();
    let (catalog, _): (Catalog, _) = read_object(
        &root.root,
        "catalog",
        MAX_CATALOG,
        &mut budget,
        path,
        read_object_bytes,
    )?;
    if catalog.revision_index.len()
        + catalog.mask_index.len()
        + catalog.frame_index.len()
        + catalog.idempotency_index.len()
        + catalog.labels.len()
        + catalog.review_index.len()
        > MAX_ENTRIES
    {
        return Err(invalid_manifest("Catalog has too many entries", path));
    }
    let source: SourceDescriptor = get(
        &catalog.source,
        "source",
        &mut budget,
        path,
        read_object_bytes,
    )?;
    let mut revisions = BTreeMap::new();
    let mut recipes = BTreeMap::<String, (Recipe, u64)>::new();
    for (id, digest) in catalog.revision_index {
        let revision: RevisionDescriptor =
            get(&digest, "revision", &mut budget, path, read_object_bytes)?;
        let recipe = match recipes.get(&revision.recipe) {
            Some((recipe, length)) => {
                budget.charge(*length, path)?;
                recipe.clone()
            }
            None => {
                let (recipe, length): (Recipe, _) = read_object(
                    &revision.recipe,
                    "recipe",
                    MAX_DESCRIPTOR,
                    &mut budget,
                    path,
                    read_object_bytes,
                )?;
                recipes.insert(revision.recipe, (recipe.clone(), length));
                recipe
            }
        };
        let label = catalog.labels.get(&id).cloned();
        revisions.insert(
            id,
            Revision {
                id: revision.id,
                parent: revision.parent,
                recipe,
                recipe_digest: revision.recipe_digest,
                label,
            },
        );
    }
    if !catalog.labels.keys().all(|id| revisions.contains_key(id)) {
        return Err(invalid_manifest(
            "Label refers to an unknown revision",
            path,
        ));
    }
    let mut frames = BTreeMap::new();
    let mut frame_settings = BTreeMap::new();
    for (id, digest) in catalog.frame_index {
        let frame: FrameDescriptor = get(&digest, "frame", &mut budget, path, read_object_bytes)?;
        if let Some(settings) = frame.settings {
            frame_settings.insert(id.clone(), settings);
        }
        frames.insert(id, frame.frame);
    }
    let masks = read_index(
        catalog.mask_index,
        "mask",
        &mut budget,
        path,
        read_object_bytes,
    )?;
    let inferences = read_index(
        catalog.idempotency_index,
        "inference",
        &mut budget,
        path,
        read_object_bytes,
    )?;
    let reviews = read_index(
        catalog.review_index,
        "review",
        &mut budget,
        path,
        read_object_bytes,
    )?;
    let mut grade_luts = grade::Luts::new();
    if catalog.grade_luts_v1.len() > grade::MAX_GRADE_LUTS {
        return Err(grade::limit_exceeded());
    }
    for digest in catalog.grade_luts_v1 {
        if !is_digest(&digest) {
            return Err(invalid_manifest("Invalid adaptive LUT digest", path));
        }
        let limit = quanta_core::ADAPTIVE_GRADE_LUT_BYTES as u64;
        budget.charge(limit, path)?;
        let bytes = read_object_bytes(&digest, limit)?;
        quanta_core::validate_adaptive_grade_lut(&bytes)?;
        budget.verified.insert(digest.clone());
        grade_luts.insert(digest, bytes.into());
    }
    if catalog.repair_patches_v1.len() > repair_patch::MAX_PATCH_COUNT {
        return Err(repair_patch::limit_exceeded());
    }
    let mut repair_patches = repair_patch::Patches::new();
    let mut remaining = repair_patch::MAX_PATCH_STORAGE;
    for (digest, length) in catalog.repair_patches_v1 {
        if !is_digest(&digest)
            || !(quanta_core::REPAIR_PATCH_HEADER as u64
                ..=quanta_core::MAX_REPAIR_PATCH_BYTES as u64)
                .contains(&length)
        {
            return Err(invalid_manifest("Invalid repair patch descriptor", path));
        }
        remaining = remaining
            .checked_sub(length)
            .ok_or_else(repair_patch::limit_exceeded)?;
        budget.charge(length, path)?;
        let bytes = read_object_bytes(&digest, length)?;
        if bytes.len() as u64 != length || sha256(&bytes) != digest {
            return Err(invalid_manifest(
                "Repair patch object differs from its descriptor",
                path,
            ));
        }
        quanta_core::RepairPatch::parse(&bytes)?;
        budget.verified.insert(digest.clone());
        repair_patches.insert(digest, bytes.into());
    }
    if catalog.relative_depth_maps_v1.len() > relative_depth::MAX_MAP_COUNT {
        return Err(relative_depth::limit_exceeded());
    }
    let mut relative_depth_maps = relative_depth::Maps::new();
    let mut remaining = relative_depth::MAX_DEPTH_STORAGE;
    for (digest, length) in catalog.relative_depth_maps_v1 {
        if !is_digest(&digest)
            || !(quanta_core::RELATIVE_DEPTH_HEADER as u64
                ..=quanta_core::MAX_RELATIVE_DEPTH_BYTES as u64)
                .contains(&length)
        {
            return Err(invalid_manifest(
                "Invalid relative depth map descriptor",
                path,
            ));
        }
        remaining = remaining
            .checked_sub(length)
            .ok_or_else(relative_depth::limit_exceeded)?;
        budget.charge(length, path)?;
        let bytes = read_object_bytes(&digest, length)?;
        if bytes.len() as u64 != length || sha256(&bytes) != digest {
            return Err(invalid_manifest(
                "Relative depth object differs from its descriptor",
                path,
            ));
        }
        budget.verified.insert(digest.clone());
        relative_depth_maps.insert(digest, bytes.into());
    }
    let manifest = Manifest {
        version: CAS_MANIFEST_VERSION,
        project_id: root.project_id,
        source: source.source,
        source_storage: source.storage,
        head: catalog.head,
        revisions,
        masks,
        frames,
        frame_settings,
        inferences,
        grade_luts,
        repair_patches,
        relative_depth_maps,
        reviews,
    };
    validate(&manifest, path)?;
    Ok((
        manifest,
        Publication {
            generation: root.generation,
            verified: budget.verified,
        },
    ))
}

pub(crate) fn write(
    manifest: &Manifest,
    generation: u64,
    prior: Option<(&Manifest, Publication)>,
    path: &Path,
    write_object: &mut ObjectWriter,
    verify_raster: &mut dyn FnMut(&Mask) -> Result<()>,
) -> Result<Vec<u8>> {
    if manifest.version != CAS_MANIFEST_VERSION || generation == 0 {
        return Err(invalid_manifest(
            "Invalid publication version or generation",
            path,
        ));
    }
    validate(manifest, path)?;
    let mut budget = Budget::new();
    let prior = prior.map(|(prior, publication)| {
        budget.verified = publication.verified;
        prior
    });
    let mut catalog = Catalog {
        source: put(
            "source",
            &SourceDescriptor {
                source: manifest.source.clone(),
                storage: manifest.source_storage.clone(),
            },
            MAX_DESCRIPTOR,
            &mut budget,
            path,
            write_object,
        )?,
        head: manifest.head.clone(),
        revision_index: BTreeMap::new(),
        mask_index: BTreeMap::new(),
        frame_index: BTreeMap::new(),
        idempotency_index: BTreeMap::new(),
        labels: BTreeMap::new(),
        grade_luts_v1: manifest.grade_luts.keys().cloned().collect(),
        repair_patches_v1: manifest
            .repair_patches
            .iter()
            .map(|(digest, bytes)| (digest.clone(), bytes.len() as u64))
            .collect(),
        relative_depth_maps_v1: manifest
            .relative_depth_maps
            .iter()
            .map(|(digest, bytes)| (digest.clone(), bytes.len() as u64))
            .collect(),
        review_index: BTreeMap::new(),
    };
    for (id, revision) in &manifest.revisions {
        let (recipe_digest, recipe_bytes) =
            encode("recipe", &revision.recipe, MAX_DESCRIPTOR, path)?;
        budget.write(&recipe_digest, &recipe_bytes, path, write_object)?;
        let descriptor = RevisionDescriptor {
            id: id.clone(),
            parent: revision.parent.clone(),
            recipe: recipe_digest,
            recipe_digest: revision.recipe_digest.clone(),
        };
        catalog.revision_index.insert(
            id.clone(),
            put(
                "revision",
                &descriptor,
                MAX_DESCRIPTOR,
                &mut budget,
                path,
                write_object,
            )?,
        );
        if let Some(label) = &revision.label {
            catalog.labels.insert(id.clone(), label.clone());
        }
    }
    for (id, mask) in &manifest.masks {
        if prior.and_then(|before| before.masks.get(id)) != Some(mask) {
            verify_raster(mask)?;
        }
        catalog.mask_index.insert(
            id.clone(),
            put(
                "mask",
                mask,
                MAX_DESCRIPTOR,
                &mut budget,
                path,
                write_object,
            )?,
        );
    }
    for (id, frame) in &manifest.frames {
        let descriptor = FrameDescriptor {
            frame: frame.clone(),
            settings: manifest.frame_settings.get(id).cloned(),
        };
        catalog.frame_index.insert(
            id.clone(),
            put(
                "frame",
                &descriptor,
                MAX_DESCRIPTOR,
                &mut budget,
                path,
                write_object,
            )?,
        );
    }
    for (key, record) in &manifest.inferences {
        let digest = put(
            "inference",
            record,
            MAX_DESCRIPTOR,
            &mut budget,
            path,
            write_object,
        )?;
        catalog.idempotency_index.insert(key.clone(), digest);
    }
    for (id, definition) in &manifest.reviews {
        let digest = put(
            "review",
            definition,
            MAX_DESCRIPTOR,
            &mut budget,
            path,
            write_object,
        )?;
        catalog.review_index.insert(id.clone(), digest);
    }
    for (digest, bytes) in &manifest.grade_luts {
        budget.write(digest, bytes, path, write_object)?;
    }
    for (digest, bytes) in &manifest.repair_patches {
        budget.write(digest, bytes, path, write_object)?;
    }
    for (digest, bytes) in &manifest.relative_depth_maps {
        budget.write(digest, bytes, path, write_object)?;
    }
    let root = Root {
        version: CAS_MANIFEST_VERSION,
        project_id: manifest.project_id.clone(),
        root: put(
            "catalog",
            &catalog,
            MAX_CATALOG,
            &mut budget,
            path,
            write_object,
        )?,
        generation,
        store_format: STORE_FORMAT,
    };
    serde_json::to_vec_pretty(&root).map_err(|error| invalid_manifest(error, path))
}

fn read_index<T: DeserializeOwned>(
    index: BTreeMap<String, String>,
    kind: &str,
    budget: &mut Budget,
    path: &Path,
    read_object_bytes: &mut ObjectReader,
) -> Result<BTreeMap<String, T>> {
    index
        .into_iter()
        .map(|(id, digest)| Ok((id, get(&digest, kind, budget, path, read_object_bytes)?)))
        .collect()
}

fn get<T: DeserializeOwned>(
    digest: &str,
    kind: &str,
    budget: &mut Budget,
    path: &Path,
    read_object_bytes: &mut ObjectReader,
) -> Result<T> {
    read_object(
        digest,
        kind,
        MAX_DESCRIPTOR,
        budget,
        path,
        read_object_bytes,
    )
    .map(|(value, _)| value)
}

fn read_object<T: DeserializeOwned>(
    digest: &str,
    expected: &str,
    max: u64,
    budget: &mut Budget,
    path: &Path,
    read_object_bytes: &mut ObjectReader,
) -> Result<(T, u64)> {
    if !is_digest(digest) {
        return Err(
            Error::new("invalid_digest", "Expected a lowercase SHA-256 digest").field("digest"),
        );
    }
    let limit = max.min(budget.remaining);
    let bytes = read_object_bytes(digest, limit)?;
    let length = bytes.len() as u64;
    if length > limit {
        return Err(invalid_manifest(
            "Catalog object exceeds the supported size",
            path,
        ));
    }
    budget.charge(length, path)?;
    let object: Object<T> =
        serde_json::from_slice(&bytes).map_err(|error| invalid_manifest(error, path))?;
    if object.kind != expected {
        return Err(invalid_manifest(
            format!("Expected {expected} object but found {}", object.kind),
            path,
        ));
    }
    budget.verified.insert(digest.to_owned());
    Ok((object.value, length))
}

fn put<T: Serialize>(
    kind: &str,
    value: &T,
    max: u64,
    budget: &mut Budget,
    path: &Path,
    write_object: &mut ObjectWriter,
) -> Result<String> {
    let (digest, bytes) = encode(kind, value, max, path)?;
    budget.write(&digest, &bytes, path, write_object)?;
    Ok(digest)
}

fn encode<T: Serialize>(kind: &str, value: &T, max: u64, path: &Path) -> Result<(String, Vec<u8>)> {
    let bytes = serde_json::to_vec(&Object {
        kind: kind.into(),
        value,
    })
    .map_err(|error| invalid_manifest(error, path))?;
    if bytes.len() as u64 > max {
        return Err(invalid_manifest(
            "Encoded object exceeds supported size",
            path,
        ));
    }
    Ok((sha256(&bytes), bytes))
}

pub(crate) fn validate(manifest: &Manifest, path: &Path) -> Result<()> {
    let invalid = |message: &str| invalid_manifest(message, path);
    if !is_digest(&manifest.project_id)
        || !is_digest(&manifest.source.identity.digest)
        || !manifest.revisions.contains_key(&manifest.head)
    {
        return Err(invalid("Invalid project, source or head identity"));
    }
    if manifest.revisions.len()
        + manifest.masks.len()
        + manifest.frames.len()
        + manifest.inferences.len()
        + manifest.reviews.len()
        + manifest
            .revisions
            .values()
            .filter(|revision| revision.label.is_some())
            .count()
        > MAX_ENTRIES
    {
        return Err(invalid("Catalog has too many entries"));
    }
    if manifest.grade_luts.len() > grade::MAX_GRADE_LUTS {
        return Err(grade::limit_exceeded());
    }
    if manifest.repair_patches.len() > repair_patch::MAX_PATCH_COUNT
        || manifest
            .repair_patches
            .values()
            .map(|bytes| bytes.len() as u64)
            .sum::<u64>()
            > repair_patch::MAX_PATCH_STORAGE
    {
        return Err(repair_patch::limit_exceeded());
    }
    relative_depth::check_limits(&manifest.relative_depth_maps, 0, 0)?;
    for bytes in manifest.relative_depth_maps.values() {
        let map = quanta_core::RelativeDepthMap::parse(bytes)?;
        map.verify_frame(manifest.frame(map.frame)?)?;
    }
    let source = &manifest.source.identity;
    let interpretation = &source.interpretation;
    if interpretation.width == 0
        || interpretation.height == 0
        || !(1..=8).contains(&interpretation.orientation)
    {
        return Err(invalid("Invalid source geometry"));
    }
    match &manifest.source_storage {
        SourceStorage::Managed { byte_length, .. } => {
            if !byte_length.is_some_and(|length| (1..=MAX_PAYLOAD).contains(&length)) {
                return Err(invalid("Invalid managed source length"));
            }
        }
        SourceStorage::Linked { locator } if !locator.is_absolute() => {
            return Err(invalid("Linked source locator is not absolute"));
        }
        SourceStorage::Linked { .. } => {}
    }
    let fingerprint = source.fingerprint();
    for (id, revision) in &manifest.revisions {
        let reproduced = Revision::new(revision.parent.clone(), revision.recipe.clone());
        if !is_digest(id)
            || id != &revision.id
            || revision.recipe_digest != reproduced.recipe_digest
            || revision.id != reproduced.id
            || &revision.recipe.source != source
            || revision
                .parent
                .as_ref()
                .is_some_and(|id| !manifest.revisions.contains_key(id))
        {
            return Err(invalid("Invalid revision identity or source"));
        }
        for node in &revision.recipe.operations {
            if let Some(digest) = quanta_core::repair_patch_digest(node) {
                manifest.validate_repair_patch(&revision.recipe, node, digest)?;
                if !revision.recipe.dependencies.contains(digest) {
                    return Err(invalid("Repair recipe is missing its patch dependency"));
                }
            }
            if quanta_core::tiled_pixel_operation(&node.kind) {
                manifest.validate_style_patches(&revision.recipe, node)?;
                if !quanta_core::style_patch_digests(node)
                    .all(|digest| revision.recipe.dependencies.contains(digest))
                {
                    return Err(invalid(
                        "Style recipe is missing a retained patch dependency",
                    ));
                }
            }
            if let Some(digest) = quanta_core::adaptive_grade_lut(node) {
                if manifest.grade_lut(digest).is_none() {
                    return Err(grade::lut_missing(digest).node(&node.id));
                }
                if !revision.recipe.dependencies.contains(digest) {
                    return Err(invalid(
                        "Adaptive grade recipe is missing its LUT dependency",
                    ));
                }
            }
        }
    }
    for (id, frame) in &manifest.frames {
        if !is_digest(id)
            || id != &frame.id
            || frame.source_fingerprint != fingerprint
            || !manifest.revisions.contains_key(&frame.revision)
            || !(1..=MAX_IMAGE_PIXELS).contains(&(u64::from(frame.width) * u64::from(frame.height)))
            || !(1..=MAX_IMAGE_PIXELS)
                .contains(&(u64::from(frame.full_width) * u64::from(frame.full_height)))
            || !frame.region.fits(frame.full_width, frame.full_height)
            || frame.source_to_frame.is_some() == frame.geometry.is_some()
        {
            return Err(invalid("Invalid frame identity, geometry or revision"));
        }
        if frame
            .geometry
            .as_ref()
            .is_some_and(|map| !map.is_valid(Some([frame.width, frame.height])))
            || frame
                .source_to_frame
                .is_some_and(|map| quanta_core::Affine(map).inverse().is_none())
        {
            return Err(invalid("Invalid frame coordinate mapping"));
        }
    }
    if !manifest
        .frame_settings
        .keys()
        .all(|id| manifest.frames.contains_key(id))
    {
        return Err(invalid("Settings refer to an unknown frame"));
    }
    for (id, mask) in &manifest.masks {
        let frame = manifest.frame(&mask.frame)?;
        if !is_digest(id)
            || id != &mask.id
            || mask.source_fingerprint != fingerprint
            || mask.source_to_frame != frame.source_to_frame
            || mask.geometry != frame.geometry
        {
            return Err(invalid("Invalid mask identity, geometry or frame"));
        }
        if mask.kind.has_selection_plane()
            && mask.kind.upstream_revision() != Some(frame.revision.as_str())
        {
            return Err(invalid(
                "Selection mask revision differs from its observation frame",
            ));
        }
        if let MaskKind::Raster {
            digest,
            width,
            height,
        } = &mask.kind
            && (!is_digest(digest) || *width != frame.width || *height != frame.height)
        {
            return Err(invalid("Invalid raster digest or shape"));
        }
        if let MaskKind::RelativeDepthRange {
            digest,
            min,
            max,
            feather,
        } = &mask.kind
        {
            if ![*min, *max, *feather]
                .into_iter()
                .all(|value| (0.0..=1.0).contains(&value))
                || min > max
            {
                return Err(invalid("Invalid relative depth range"));
            }
            manifest.relative_depth_for_frame(digest, frame)?;
        }
    }
    for (key, record) in &manifest.inferences {
        if key.is_empty()
            || !is_digest(&record.request_digest)
            || !record
                .mask_ids
                .iter()
                .all(|id| manifest.masks.contains_key(id))
        {
            return Err(invalid(
                "Invalid inference receipt or missing mask reference",
            ));
        }
    }
    review::validate_definitions(manifest)
        .map_err(|error| invalid_manifest(error.message, path))?;
    validate_edges(manifest, path)
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Edge<'a> {
    Revision(&'a str),
    Mask(&'a str),
}

fn validate_edges(manifest: &Manifest, path: &Path) -> Result<()> {
    let mut completed = BTreeSet::new();
    let mut active = BTreeSet::new();
    let roots = manifest
        .revisions
        .keys()
        .map(|id| Edge::Revision(id))
        .chain(manifest.masks.keys().map(|id| Edge::Mask(id)));
    for root in roots {
        let mut pending = vec![(root, false)];
        while let Some((edge, done)) = pending.pop() {
            if completed.contains(&edge) {
                continue;
            }
            if done {
                active.remove(&edge);
                completed.insert(edge);
                continue;
            }
            if !active.insert(edge) {
                return Err(invalid_manifest("Catalog dependency cycle", path));
            }
            if active.len() > 1024 {
                return Err(invalid_manifest(
                    "Catalog dependency depth exceeds the limit",
                    path,
                ));
            }
            pending.push((edge, true));
            match edge {
                Edge::Revision(id) => {
                    let revision = manifest.revision(id)?;
                    for operation in &revision.recipe.operations {
                        for (_, mask) in operation_mask_references(operation) {
                            pending.push((Edge::Mask(mask), false));
                        }
                        if let Some(sample) = retouch_sample_revision(operation) {
                            pending.push((Edge::Revision(sample), false));
                        }
                    }
                }
                Edge::Mask(id) => {
                    let kind = &manifest.mask(id)?.kind;
                    pending.extend(
                        kind.child_masks()
                            .map(|(_, child)| (Edge::Mask(child), false)),
                    );
                    if let Some(upstream) = kind.upstream_revision() {
                        pending.push((Edge::Revision(upstream), false));
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(feature = "native")]
pub(crate) fn transfer_raster(store: &Store, mask: &Mask, writer: impl Write) -> Result<()> {
    let MaskKind::Raster {
        digest,
        width,
        height,
    } = &mask.kind
    else {
        return Err(Error::new("invalid_mask", "Expected raster coverage").field("mask"));
    };
    let expected = u64::from(*width) * u64::from(*height);
    let result = (|| {
        if !(1..=MAX_IMAGE_PIXELS).contains(&expected) {
            return Err(Error::new(
                "invalid_mask",
                "Raster dimensions exceed the supported grid",
            ));
        }
        let path = files::object_path(store.root(), digest)?;
        let file = files::open_blob(store.root(), &path, digest)?;
        verify_raster_payload(file, &path, digest, expected, writer)
    })();
    result.map_err(|error| error.detail("mask", mask.id.as_str()))
}

#[cfg(feature = "native")]
pub(crate) fn verify_raster(store: &Store, mask: &Mask) -> Result<()> {
    if matches!(mask.kind, MaskKind::Raster { .. }) {
        transfer_raster(store, mask, io::sink())?;
    }
    Ok(())
}

#[cfg(feature = "native")]
fn verify_raster_payload(
    file: File,
    path: &Path,
    digest: &str,
    expected_length: u64,
    writer: impl Write,
) -> Result<()> {
    let length = files::checked_length(&file, MAX_IMAGE_PIXELS, path)?;
    if length != expected_length {
        return Err(Error::new(
            "invalid_mask",
            "Raster coverage length differs from its shape",
        )
        .detail("digest", digest)
        .detail("expected_length", expected_length)
        .detail("observed_length", length));
    }
    files::transfer_verified(file, digest, expected_length, path, writer)?;
    Ok(())
}
