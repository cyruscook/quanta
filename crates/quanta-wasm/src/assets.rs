use std::collections::{BTreeMap, BTreeSet};

use quanta_core::{
    ADAPTIVE_GRADE_LUT_BYTES, Error, Frame, Mask, MaskKind, QResult, RENDERER_VERSION, Recipe,
    ResolvedPlan, Revision, adaptive_grade_lut, operation_masks, repair_patch_digest,
    retouch_sample_revision, style_patch_digests,
};
use quanta_render::{
    REMOVE_FIXED_SCRATCH_BYTES, REMOVE_SCRATCH_BYTES_PER_PIXEL, REPAIR_SCRATCH_BYTES_PER_PIXEL,
    TONE_EQUALIZER_SCRATCH_BYTES_PER_PIXEL, blur_scratch_bytes,
};

use crate::{
    MAX_EXPORT_RENDER_BYTES, MAX_RASTER_BYTES, MAX_RENDER_BYTES, MAX_SOURCE_PIXELS, ViewerSource,
    memory_limit,
};

const MAX_DEPENDENCY_DEPTH: usize = 64;
const MAX_RASTER_DEPENDENCIES: usize = 128;

#[derive(serde::Deserialize)]
pub(super) struct Manifest {
    pub version: u32,
    pub source: ViewerSource,
    pub head: String,
    pub revisions: BTreeMap<String, Revision>,
    #[serde(default)]
    pub masks: BTreeMap<String, Mask>,
    #[serde(default)]
    repair_patches_v1: BTreeMap<String, u64>,
    #[serde(default)]
    relative_depth_maps_v1: BTreeMap<String, u64>,
    #[serde(default)]
    frames: BTreeMap<String, Frame>,
}

impl Manifest {
    pub fn verified_revision(&self, id: &str) -> QResult<&Revision> {
        let revision = self.revisions.get(id).ok_or_else(|| {
            Error::new(
                "revision_not_found",
                "Revision is unavailable in this document",
            )
            .field("revision")
            .detail("revision", id)
        })?;
        let canonical = Revision::new(revision.parent.clone(), revision.recipe.clone());
        if canonical.id != id
            || revision.id != id
            || canonical.recipe_digest != revision.recipe_digest
        {
            return Err(Error::new(
                "revision_digest_mismatch",
                "Revision contents differ from their recorded identity",
            )
            .field("revision")
            .detail("revision", id));
        }
        revision.recipe.require_renderer()?;
        if revision.recipe.source != self.source.identity {
            return Err(
                Error::new("source_mismatch", "Revision belongs to a different source")
                    .field("revision")
                    .detail("revision", id),
            );
        }
        Ok(revision)
    }
}

pub(super) struct Dependencies<'a> {
    manifest: &'a Manifest,
    fingerprint: String,
    profile_digests: Vec<&'a str>,
    resident_source_bytes: u64,
    development_scratch_bytes: u64,
    pub recipes: BTreeMap<String, Recipe>,
    pub rasters: BTreeMap<String, u64>,
    mask_pins: BTreeMap<String, MaskPins>,
    active_revisions: BTreeSet<String>,
    active_masks: BTreeSet<String>,
    mask_guides: BTreeSet<String>,
    luminance: BTreeSet<String>,
    selection_planes: u64,
    refinement: bool,
    retouch: BTreeSet<(String, String)>,
    scratch_bytes_per_pixel: u64,
    fixed_scratch_bytes: u64,
    neighborhood_scratch_bytes: u64,
}

struct MaskPins {
    digests: BTreeSet<String>,
    upstream_digests: BTreeSet<String>,
}

impl<'a> Dependencies<'a> {
    pub fn new(
        manifest: &'a Manifest,
        profile_digests: Vec<&'a str>,
        resident_source_bytes: u64,
        development_scratch_bytes: u64,
    ) -> Self {
        Self {
            manifest,
            fingerprint: manifest.source.identity.fingerprint(),
            profile_digests,
            resident_source_bytes,
            development_scratch_bytes,
            recipes: BTreeMap::new(),
            rasters: BTreeMap::new(),
            mask_pins: BTreeMap::new(),
            active_revisions: BTreeSet::new(),
            active_masks: BTreeSet::new(),
            mask_guides: BTreeSet::new(),
            luminance: BTreeSet::new(),
            selection_planes: 0,
            refinement: false,
            retouch: BTreeSet::new(),
            scratch_bytes_per_pixel: 0,
            fixed_scratch_bytes: 0,
            neighborhood_scratch_bytes: 0,
        }
    }

    pub fn add_revision(&mut self, id: &str, depth: usize) -> QResult<()> {
        if self.recipes.contains_key(id) {
            return Ok(());
        }
        check_depth(depth)?;
        if !self.active_revisions.insert(id.to_owned()) {
            return Err(
                Error::new("revision_cycle", "A working revision depends on itself")
                    .field("revision")
                    .detail("revision", id),
            );
        }
        let recipe = &self.manifest.verified_revision(id)?.recipe;
        for profile in &self.profile_digests {
            require_pin(recipe, id, profile)?;
        }
        for node in &recipe.operations {
            for digest in repair_patch_digest(node)
                .into_iter()
                .chain(style_patch_digests(node))
            {
                let length = self
                    .manifest
                    .repair_patches_v1
                    .get(digest)
                    .copied()
                    .filter(|length| {
                        (quanta_core::REPAIR_PATCH_HEADER as u64
                            ..=quanta_core::MAX_REPAIR_PATCH_BYTES as u64)
                            .contains(length)
                    })
                    .ok_or_else(|| {
                        Error::new(
                            "artifact_unavailable",
                            "Retained pixel patch descriptor is missing",
                        )
                        .node(&node.id)
                        .field(
                            if quanta_core::tiled_pixel_operation(&node.kind) {
                                "params.patches"
                            } else {
                                "params.patch"
                            },
                        )
                    })?;
                require_pin(recipe, id, digest).map_err(|error| error.node(&node.id))?;
                self.rasters.insert(digest.to_owned(), length);
            }
            if let Some(digest) = adaptive_grade_lut(node) {
                if !valid_digest(digest) {
                    return Err(Error::new("invalid_digest", "Invalid grade LUT digest")
                        .node(&node.id)
                        .field("lut"));
                }
                require_pin(recipe, id, digest).map_err(|error| error.node(&node.id))?;
                self.rasters
                    .insert(digest.to_owned(), ADAPTIVE_GRADE_LUT_BYTES as u64);
            }
            for mask in operation_masks(node) {
                self.add_mask(mask, depth + 1)?;
                let pins = &self.mask_pins[mask];
                let upstream = pins
                    .upstream_digests
                    .iter()
                    .filter(|_| recipe.renderer_version == RENDERER_VERSION);
                for pin in pins.digests.iter().chain(upstream) {
                    require_pin(recipe, id, pin).map_err(|error| error.node(&node.id))?;
                }
            }
            if let Some(sample) = retouch_sample_revision(node) {
                self.add_revision(sample, depth + 1)?;
                require_pin(recipe, id, &self.manifest.revisions[sample].recipe_digest)
                    .map_err(|error| error.node(&node.id))?;
                self.retouch
                    .insert((sample.to_owned(), recipe.baseline.working_space.clone()));
            }
            let scratch = match node.kind.as_str() {
                "tone_equalizer" => TONE_EQUALIZER_SCRATCH_BYTES_PER_PIXEL,
                "denoise" | "texture" | "local_contrast" | "blur" => {
                    let source = &recipe.source.interpretation;
                    let bytes = if node.kind == "blur" {
                        blur_scratch_bytes(node, source.width, source.height)
                    } else {
                        quanta_render::detail_scratch_bytes(node, source.width, source.height)
                    };
                    self.neighborhood_scratch_bytes = self.neighborhood_scratch_bytes.max(bytes);
                    0
                }
                "clone" | "heal" | "lens_chromatic_aberration" => 16,
                "repair" => REPAIR_SCRATCH_BYTES_PER_PIXEL as u64,
                "remove" => {
                    self.fixed_scratch_bytes = REMOVE_FIXED_SCRATCH_BYTES as u64;
                    REMOVE_SCRATCH_BYTES_PER_PIXEL as u64
                }
                _ => 0,
            };
            self.scratch_bytes_per_pixel = self.scratch_bytes_per_pixel.max(scratch);
        }
        if self.rasters.len() > MAX_RASTER_DEPENDENCIES {
            return Err(
                memory_limit("The revision exceeds the browser dependency limit").field("revision"),
            );
        }
        self.active_revisions.remove(id);
        self.recipes.insert(id.to_owned(), recipe.clone());
        Ok(())
    }

    pub fn add_mask(&mut self, id: &str, depth: usize) -> QResult<()> {
        if self.mask_pins.contains_key(id) {
            return Ok(());
        }
        check_depth(depth)?;
        if !self.active_masks.insert(id.to_owned()) {
            return Err(
                Error::new("mask_cycle", "The mask definition contains a cycle")
                    .field("mask")
                    .detail("mask", id),
            );
        }
        let mask = self.manifest.masks.get(id).ok_or_else(|| {
            Error::new("mask_not_found", "The document does not retain this mask")
                .field("mask")
                .detail("mask", id)
        })?;
        let frame = self.manifest.frames.get(&mask.frame).ok_or_else(|| {
            Error::new(
                "frame_mismatch",
                "The document does not retain the mask observation frame",
            )
            .field("mask")
            .detail("mask", id)
            .detail("frame", mask.frame.as_str())
        })?;
        if mask.source_fingerprint != self.fingerprint
            || frame.source_fingerprint != self.fingerprint
        {
            return Err(
                Error::new("frame_mismatch", "Mask belongs to a different source")
                    .field("mask")
                    .detail("mask", id),
            );
        }
        let canonical = quanta_render::create_mask(frame, mask.kind.clone())?;
        if canonical != *mask || canonical.id != id {
            return Err(Error::new(
                "mask_digest_mismatch",
                "Mask contents differ from their recorded identity",
            )
            .field("mask")
            .detail("mask", id));
        }

        let mut pins = MaskPins {
            digests: BTreeSet::from([id.to_owned()]),
            upstream_digests: BTreeSet::new(),
        };
        for (_, child) in mask.kind.child_masks() {
            self.add_mask(child, depth + 1)?;
            let child_pins = &self.mask_pins[child];
            pins.digests.extend(child_pins.digests.iter().cloned());
            pins.upstream_digests
                .extend(child_pins.upstream_digests.iter().cloned());
        }
        if let Some(revision) = mask.kind.upstream_revision() {
            self.add_revision(revision, depth + 1)?;
            if mask.kind.uses_working_pixels() {
                self.mask_guides.insert(revision.to_owned());
            }
            if matches!(mask.kind, MaskKind::LuminanceRange { .. }) {
                self.luminance.insert(revision.to_owned());
            }
            pins.upstream_digests
                .insert(self.manifest.revisions[revision].recipe_digest.clone());
        }
        self.selection_planes += u64::from(mask.kind.has_selection_plane());
        self.refinement |= matches!(mask.kind, MaskKind::Refine { .. });
        if let MaskKind::RelativeDepthRange { digest, .. } = &mask.kind {
            let length = self
                .manifest
                .relative_depth_maps_v1
                .get(digest)
                .copied()
                .filter(|bytes| {
                    (quanta_core::RELATIVE_DEPTH_HEADER as u64
                        ..=quanta_core::MAX_RELATIVE_DEPTH_BYTES as u64)
                        .contains(bytes)
                })
                .ok_or_else(|| {
                    Error::new(
                        "artifact_unavailable",
                        "Retained relative depth map is missing",
                    )
                    .field("mask")
                    .detail("digest", digest.as_str())
                })?;
            if let Some(prior) = self.rasters.insert(digest.clone(), length)
                && prior != length
            {
                return Err(Error::new(
                    "invalid_mask_data",
                    "Depth map length conflicts with another object",
                )
                .field("mask")
                .detail("digest", digest.as_str()));
            }
            pins.digests.insert(digest.clone());
        }
        if let MaskKind::Raster {
            digest,
            width,
            height,
        } = &mask.kind
        {
            let pixels = u64::from(*width) * u64::from(*height);
            if pixels == 0 || pixels > MAX_SOURCE_PIXELS {
                return Err(
                    memory_limit("Raster coverage exceeds the browser pixel limit")
                        .field("mask")
                        .detail("mask", id)
                        .detail("digest", digest.as_str()),
                );
            }
            if !valid_digest(digest) {
                return Err(
                    Error::new("invalid_digest", "Invalid raster coverage digest")
                        .field("mask")
                        .detail("mask", id),
                );
            }
            if let Some(prior) = self.rasters.insert(digest.clone(), pixels)
                && prior != pixels
            {
                return Err(Error::new(
                    "invalid_mask_data",
                    "Raster coverage has inconsistent recorded dimensions",
                )
                .field("mask")
                .detail("digest", digest.as_str()));
            }
            pins.digests.insert(digest.clone());
        }
        if self.rasters.len() > MAX_RASTER_DEPENDENCIES {
            return Err(
                memory_limit("This revision exceeds the browser dependency limit").field("mask"),
            );
        }
        self.active_masks.remove(id);
        self.mask_pins.insert(id.to_owned(), pins);
        Ok(())
    }

    pub fn check_memory(
        &self,
        plan: &ResolvedPlan,
        output_pixels: u64,
        coverage_only: bool,
        bounded_encoding: bool,
        display_bytes: u64,
    ) -> QResult<u64> {
        let raster_bytes: u64 = self.rasters.values().sum();
        let source_pixels = u64::from(plan.source_grid.width) * u64::from(plan.source_grid.height);
        let resident = self.resident_source_bytes
            + raster_bytes
            + source_pixels
                * (self.retouch.len() as u64 * 16
                    + (self.luminance.len() as u64 + self.selection_planes) * 4);
        let geometry = &plan.geometry;
        let geometry_peak = if geometry.explicit_map && !coverage_only {
            geometry
                .map
                .steps
                .iter()
                .map(|step| {
                    let size = |[w, h]: [u32; 2]| u64::from(w) * u64::from(h);
                    size(step.input) + size(step.output)
                })
                .max()
                .unwrap_or(0)
                .max(u64::from(geometry.width) * u64::from(geometry.height) + output_pixels)
                * 16
        } else {
            0
        };
        let selection_scratch = source_pixels
            * quanta_render::SELECTION_SCRATCH_BYTES_PER_PIXEL
            * u64::from(self.refinement);
        let develop_peak = if coverage_only && self.mask_guides.is_empty() {
            selection_scratch
        } else {
            let working_planes = self.mask_guides.len() as u64 + u64::from(!coverage_only);
            let scratch = source_pixels * self.scratch_bytes_per_pixel + self.fixed_scratch_bytes;
            source_pixels * 16 * working_planes
                + scratch.max(self.neighborhood_scratch_bytes)
                + selection_scratch
        };
        let output_peak = (source_pixels * 16 + output_pixels * 16).max(output_pixels * 48);
        let render_peak = geometry_peak.max(develop_peak + self.development_scratch_bytes);
        let estimate = resident + render_peak.max(output_peak) + display_bytes;
        // The larger download budget is for the 8-bit JPEG/PNG delivery buffers.
        // Replay scratch and output sharpening stay on the preview budget.
        let max_bytes = if bounded_encoding
            && resident + render_peak + display_bytes <= MAX_RENDER_BYTES
            && !plan
                .recipe
                .operations
                .iter()
                .any(|node| node.kind == "sharpen")
        {
            MAX_EXPORT_RENDER_BYTES
        } else {
            MAX_RENDER_BYTES
        };
        if raster_bytes > MAX_RASTER_BYTES || estimate > max_bytes {
            return Err(memory_limit(
                "The candidate's working buffers exceed the browser memory limit",
            )
            .field("resolution")
            .detail("estimated_bytes", estimate)
            .detail("max_bytes", max_bytes));
        }
        Ok((max_bytes - estimate)
            .min(MAX_RENDER_BYTES.saturating_sub(resident + render_peak + display_bytes)))
    }
}

pub(super) fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn require_pin(recipe: &Recipe, id: &str, digest: &str) -> QResult<()> {
    if !recipe.dependencies.contains(digest) {
        return Err(Error::new(
            "dependency_digest_mismatch",
            "The revision does not pin its recorded dependency",
        )
        .field("revision")
        .detail("revision", id)
        .detail("digest", digest));
    }
    Ok(())
}

fn check_depth(depth: usize) -> QResult<()> {
    if depth >= MAX_DEPENDENCY_DEPTH {
        return Err(
            memory_limit("The revision dependency chain exceeds the browser limit")
                .field("revision"),
        );
    }
    Ok(())
}
