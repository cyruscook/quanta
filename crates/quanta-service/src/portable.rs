//! Typed command logic shared by the native and browser host adapters.

use quanta_core::{
    Edit, Frame, MaskKind, Node, Recipe, Source, SourceIdentity, available_operations_for_renderer,
    operation_schema_for_renderer, sha256,
};
use quanta_io::{ImageInfo, RawLayout};
use quanta_render::RenderSpec;
use quanta_store::{Manifest, SourceStorage};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    ApplyRequest, ApplyResult, ApplyWarning, DescribeRequest, DescribeResult, Error, MaskRequest,
    MaskResult, Result, RevisionResult, SaveRequest, SourceMode, retouch,
};

pub use crate::discover::discover;

const MAX_SOURCE_PIXELS: u64 = 24_000_000;
const MAX_SOURCE_BYTES: usize = 128 * 1024 * 1024;

pub fn create_project(
    project_id: String,
    source_bytes: &[u8],
    plane: Option<u32>,
    interpretation: Option<&str>,
) -> Result<Manifest> {
    if source_bytes.len() > MAX_SOURCE_BYTES {
        return Err(Error::new(
            "source_size_limit",
            "Source exceeds the browser input byte limit",
        )
        .field("source")
        .detail("max_bytes", MAX_SOURCE_BYTES as u64));
    }
    let decoded =
        quanta_io::decode_limited(source_bytes, plane, interpretation, MAX_SOURCE_PIXELS)?;
    let (source, recipe) = initial_recipe(
        sha256(source_bytes),
        &decoded.info,
        interpretation.map(str::to_owned),
    )?;
    quanta_store::portable::create_project(project_id, source, source_bytes, recipe)
}

pub(crate) fn initial_recipe(
    digest: String,
    info: &ImageInfo,
    interpretation_override: Option<String>,
) -> Result<(Source, Recipe)> {
    let identity = SourceIdentity {
        digest,
        plane: info.plane,
        interpretation: info.interpretation.clone(),
    };
    let mut recipe = Recipe::new(identity.clone());
    recipe
        .dependencies
        .extend(source_profile_digests(info).map(str::to_owned));
    if info
        .raw
        .as_ref()
        .is_some_and(|raw| matches!(raw.layout, RawLayout::Bayer(_)))
    {
        recipe = recipe.patch(&[Edit::Insert {
            node: Node {
                id: "bayer_demosaic".into(),
                kind: "demosaic".into(),
                version: 1,
                params: Default::default(),
                mask: None,
            },
            after: None,
        }])?;
    }
    let source = Source {
        identity,
        interpretation_override,
        metadata: to_json(info)?,
    };
    Ok((source, recipe))
}

pub(crate) fn source_profile_digests(info: &ImageInfo) -> impl Iterator<Item = &str> {
    info.profile_digests()
}

pub(crate) fn source_mode(storage: &SourceStorage) -> SourceMode {
    match storage {
        SourceStorage::Managed { .. } => SourceMode::Managed,
        SourceStorage::Linked { .. } => SourceMode::Linked,
    }
}

pub fn describe(
    manifest: Manifest,
    request: DescribeRequest,
    models: Vec<crate::DescribeModel>,
    model_discovery_error: Option<Error>,
    codec_support: Value,
) -> Result<DescribeResult> {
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
    let revision = manifest
        .revision(request.revision.as_deref().unwrap_or(&manifest.head))?
        .clone();
    let renderer = revision.recipe.renderer_version.as_str();
    let builtin = revision.recipe.renderer_available();
    let operations = if builtin {
        available_operations_for_renderer(manifest.source.identity.interpretation.domain, renderer)?
            .into_iter()
            .filter(|schema| {
                schema.kind != "demosaic"
                    || manifest.source.metadata["raw"]["layout"]["bayer"].is_array()
            })
            .collect()
    } else {
        Vec::new()
    };
    let operation = operation
        .map(|(kind, version)| operation_schema_for_renderer(kind, version, renderer))
        .transpose()?;
    let resolved_plan = builtin
        .then(|| manifest.resolve_plan(&revision.recipe))
        .transpose()?;
    Ok(DescribeResult {
        document: request.document,
        manifest_version: manifest.version,
        operations,
        renderer_version: revision.recipe.renderer_version.clone(),
        renderer_available: builtin,
        resolved_plan,
        revision,
        source_mode: source_mode(&manifest.source_storage),
        linked_locator: match &manifest.source_storage {
            SourceStorage::Linked { locator } => Some(locator.clone()),
            SourceStorage::Managed { .. } => None,
        },
        source: manifest.source,
        head: manifest.head,
        revisions: manifest.revisions,
        masks: manifest.masks,
        inferences: manifest.inferences,
        operation,
        models,
        model_packs: Vec::new(),
        model_discovery_error,
        codec_support,
        lens_calibrations: quanta_core::available_lens_calibrations(),
        lens_profiles: quanta_core::available_lens_profiles(),
    })
}

pub fn apply(manifest: &mut Manifest, mut request: ApplyRequest) -> Result<ApplyResult> {
    prepare_edits(manifest, &request.base_revision, &mut request.edits)?;
    let (revision, warnings) =
        manifest.apply_checked_with(&request.base_revision, &request.edits, check_candidate)?;
    Ok(ApplyResult {
        document: request.document,
        revision,
        warnings,
    })
}

pub(crate) fn prepare_edits(manifest: &Manifest, base: &str, edits: &mut [Edit]) -> Result<()> {
    manifest.revision(base)?.recipe.require_renderer()?;
    retouch::resolve_edit_frames(manifest, base, edits)
}

pub(crate) fn check_candidate(manifest: &Manifest, recipe: &Recipe) -> Result<Vec<ApplyWarning>> {
    quanta_render::validate_geometry(recipe)?;
    Ok(retouch::clone_grade_warnings(manifest, recipe))
}

pub fn save(manifest: &mut Manifest, request: SaveRequest) -> Result<RevisionResult> {
    let revision = manifest.save(&request.revision, &request.expected_head)?;
    Ok(RevisionResult {
        document: request.document,
        revision,
    })
}

pub fn record_frame(manifest: &mut Manifest, frame: &Frame, settings: &RenderSpec) -> Result<()> {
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

pub fn parse_request<T: DeserializeOwned>(value: Value) -> Result<T> {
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

pub(crate) fn to_json(value: impl Serialize) -> Result<Value> {
    serde_json::to_value(value)
        .map_err(|error| Error::new("serialization_error", error.to_string()))
}

pub fn mask(manifest: &mut Manifest, request: MaskRequest) -> Result<MaskResult> {
    let frame = manifest.frame(&request.frame)?;
    validate_mask_geometry(manifest, frame, &request.geometry)?;
    let mask = quanta_render::create_mask(frame, request.geometry)?;
    manifest.masks.insert(mask.id.clone(), mask.clone());
    Ok(MaskResult {
        document: request.document,
        mask,
    })
}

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
