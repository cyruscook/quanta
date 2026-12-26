use std::collections::{BTreeMap, BTreeSet};

use quanta_core::{
    Error, MaskKind, Node, PlanGrid, PlanStepKind, QResult, Recipe, ResolvedPlan, SignalState,
    Stage, digest_json, operation_mask_references, retouch_sample_revision,
};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{MaskResources, RenderSettings, masks::load_mask};

const MAX_DEPENDENCY_DEPTH: usize = 128;

#[derive(Clone, Copy, Debug, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KernelClass {
    DecodedSource,
    WorkingBaseline,
    Pointwise,
    Neighborhood,
    Nonlocal,
    Geometry,
    Coverage,
    Observation,
}

#[derive(Clone, Debug, JsonSchema, Serialize)]
pub struct GraphInput {
    pub role: String,
    pub node: String,
}

#[derive(Clone, Debug, JsonSchema, Serialize)]
pub struct GraphNode {
    pub id: String,
    pub kernel: KernelClass,
    pub operation: String,
    pub inputs: Vec<GraphInput>,
    pub grid: PlanGrid,
    pub signal: Option<SignalState>,
}

#[derive(Clone, Debug, Default, JsonSchema, Serialize)]
pub struct ExecutionGraph {
    pub nodes: BTreeMap<String, GraphNode>,
    pub root: String,
}

pub(crate) struct Development {
    pub plan: ResolvedPlan,
    pub steps: Vec<usize>,
    // Each position counts how many scalar operations are covered by this checkpoint.
    pub cuts: BTreeMap<usize, String>,
    pub root: String,
}

impl Development {
    pub fn pointwise_region_safe(&self) -> QResult<bool> {
        let interpretation = &self.plan.recipe.source.interpretation;
        if interpretation.domain == quanta_core::InputDomain::Raw
            || interpretation.alpha == quanta_core::Alpha::Premultiplied
        {
            return Ok(false);
        }
        let mut bound = 1.0;
        for &index in &self.steps {
            let PlanStepKind::Operation {
                node,
                stage: Stage::Light,
            } = &self.plan.steps[index].kind
            else {
                return Ok(false);
            };
            let Some(next) = crate::adjust::regional_bound(node, bound)? else {
                return Ok(false);
            };
            bound = next;
        }
        Ok(true)
    }
}

#[derive(Default)]
pub(crate) struct CompiledInputs {
    pub retained: BTreeMap<String, Development>,
    masks: BTreeMap<String, String>,
}

pub(crate) struct Compiler<'a> {
    pub resources: MaskResources<'a>,
    pub graph: ExecutionGraph,
    pub inputs: CompiledInputs,
    active_masks: BTreeSet<String>,
    active_revisions: BTreeSet<String>,
    pub fingerprint: String,
    grid: PlanGrid,
}

impl<'a> Compiler<'a> {
    pub fn new(plan: &ResolvedPlan, resources: MaskResources<'a>) -> Self {
        Self::for_source(
            plan.recipe.source.fingerprint(),
            plan.source_grid,
            resources,
        )
    }

    pub fn for_source(fingerprint: String, grid: PlanGrid, resources: MaskResources<'a>) -> Self {
        Self {
            resources,
            graph: ExecutionGraph::default(),
            inputs: CompiledInputs::default(),
            active_masks: BTreeSet::new(),
            active_revisions: BTreeSet::new(),
            fingerprint,
            grid,
        }
    }

    pub fn development(&mut self, plan: ResolvedPlan) -> QResult<Development> {
        let source = self.node(
            KernelClass::DecodedSource,
            "decode",
            Vec::new(),
            plan.source_grid,
            Some(plan.source),
            &plan.recipe.source,
        );
        let sensor = plan
            .steps
            .iter()
            .filter_map(|step| match &step.kind {
                PlanStepKind::Operation { node, stage } if *stage <= Stage::SensorRecovery => {
                    Some((&node.kind, node.version, &node.params))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut image = self.node(
            KernelClass::WorkingBaseline,
            "source-grid-development",
            vec![input("source", &source)],
            plan.source_grid,
            Some(plan.working),
            &(
                &plan.renderer_version,
                &plan.recipe.baseline.working_space,
                sensor,
            ),
        );
        let mut cuts = BTreeMap::from([(0, action_key(&image, "working-rgba-f32-le-v1"))]);
        let mut steps = Vec::new();
        let mut expensive_cuts = BTreeSet::new();
        for (index, step) in plan.steps.iter().enumerate() {
            let PlanStepKind::Operation { node, stage } = &step.kind else {
                continue;
            };
            let mut inputs = vec![input("image", &image)];
            let mut immutable_pins = step.dependencies.clone();
            for (field, id) in operation_mask_references(node) {
                let mask = self.mask(id)?;
                inputs.push(input(&field, &mask));
                immutable_pins.remove(id);
            }
            if let Some(digest) = quanta_core::adaptive_grade_lut(node) {
                let bytes = crate::adaptive_lut::load(&self.resources, digest, node)?;
                quanta_core::validate_adaptive_grade_lut(bytes)?;
                if quanta_core::sha256(bytes) != digest {
                    return Err(Error::new(
                        "blob_digest_mismatch",
                        "Adaptive grade LUT digest differs",
                    )
                    .field("params.lut")
                    .node(&node.id)
                    .detail("digest", digest));
                }
            }
            if let Some(revision) = retouch_sample_revision(node) {
                let sample = self.revision(revision, RetainedRole::Retouch(node))?;
                inputs.push(input("sample_revision", &sample));
                immutable_pins.remove(revision);
            }
            if !matches!(stage, Stage::Optics | Stage::Light | Stage::Detail) {
                continue;
            }
            let mut parameters = node.params.clone();
            for field in [
                "sampling_mask",
                "protection_mask",
                "donor_regions",
                "sample_revision",
            ] {
                parameters.remove(field);
            }
            let kernel = match (*stage, node.kind.as_str()) {
                (_, "film_grain") => KernelClass::Pointwise,
                (_, "remove") => KernelClass::Nonlocal,
                (_, "heal") if node.version == 2 => KernelClass::Nonlocal,
                (_, "dehaze") if !node.params.contains_key("atmospheric_light") => {
                    KernelClass::Nonlocal
                }
                (_, "lens_chromatic_aberration") if node.version == 2 => KernelClass::Nonlocal,
                (Stage::Detail, _)
                | (_, "tone_equalizer" | "dehaze" | "defringe" | "chroma_moire") => {
                    KernelClass::Neighborhood
                }
                _ => KernelClass::Pointwise,
            };
            image = self.node(
                kernel,
                &node.kind,
                inputs,
                plan.source_grid,
                Some(plan.working),
                &(node.version, parameters, immutable_pins),
            );
            steps.push(index);
            let position = steps.len();
            if *stage == Stage::Optics || kernel != KernelClass::Pointwise {
                expensive_cuts.insert(position);
            }
            cuts.insert(position, action_key(&image, "working-rgba-f32-le-v1"));
        }
        let count = steps.len();
        cuts.retain(|position, _| {
            *position == 0
                || *position >= count.saturating_sub(1)
                || expensive_cuts.contains(position)
        });
        Ok(Development {
            plan,
            steps,
            cuts,
            root: image,
        })
    }

    pub fn observation(
        &mut self,
        development: &Development,
        settings: &RenderSettings,
        mapping: &impl Serialize,
    ) -> QResult<String> {
        let plan = &development.plan;
        let mut grid = plan.output_grid;
        grid.width = settings.full_width;
        grid.height = settings.full_height;
        let mut inputs = Vec::new();
        if settings.coverage.is_none() {
            let projection = self.node(
                KernelClass::Geometry,
                "resample",
                vec![input("image", &development.root)],
                grid,
                Some(plan.working),
                &(mapping, &settings.resampling, &settings.edge_handling),
            );
            inputs.push(input("image", &projection));
        }
        if let Some(id) = settings.coverage.as_ref().or(settings.overlay.as_ref()) {
            let mask = self.mask(id)?;
            inputs.push(input(
                if settings.coverage.is_some() {
                    "coverage"
                } else {
                    "overlay"
                },
                &mask,
            ));
        }
        let mut resolved = settings.clone();
        // Mask identity is bound through the corresponding role, independently of its provenance ID.
        resolved.coverage = None;
        resolved.overlay = None;
        resolved.lens_calibrations.clear();
        let output = self.node(
            KernelClass::Observation,
            "render",
            inputs,
            grid,
            None,
            &(resolved, mapping),
        );
        self.graph.root.clone_from(&output);
        Ok(action_key(&output, "rendered-rgba-f32-le-v1"))
    }

    pub fn mask(&mut self, id: &str) -> QResult<String> {
        if let Some(program) = self.inputs.masks.get(id) {
            return Ok(program.clone());
        }
        self.check_depth()?;
        if !self.active_masks.insert(id.to_owned()) {
            return Err(
                Error::new("mask_cycle", "The mask definition contains a cycle")
                    .field("mask")
                    .detail("mask", id),
            );
        }
        let mask = load_mask(self.resources, id, &self.fingerprint)?;
        let mut inputs = Vec::new();
        let mut kind = mask.kind.clone();
        match &mut kind {
            MaskKind::RadialGradient {
                version,
                center,
                radii,
                rotation_degrees,
                feather,
            } => {
                crate::masks::validate_radial_gradient(
                    *version,
                    *center,
                    *radii,
                    *rotation_degrees,
                    *feather,
                )
                .map_err(|error| error.detail("mask", id))?;
            }
            MaskKind::Combine { left, right, .. } => {
                for (role, child) in [("left", left), ("right", right)] {
                    inputs.push(input(role, &self.mask(child)?));
                    child.clear();
                }
            }
            MaskKind::LuminanceRange {
                upstream_revision, ..
            } => {
                let upstream = self.revision(upstream_revision, RetainedRole::Mask(id))?;
                inputs.push(input("luminance", &upstream));
                upstream_revision.clear();
            }
            MaskKind::SampledColor {
                version,
                include,
                exclude,
                tolerance,
                upstream_revision,
            } => {
                crate::selection::validate_version(*version)
                    .map_err(|error| error.detail("mask", id))?;
                crate::selection::validate_samples(include, exclude, *tolerance)
                    .map_err(|error| error.detail("mask", id))?;
                let upstream = self.revision(upstream_revision, RetainedRole::Mask(id))?;
                inputs.push(input("color_samples", &upstream));
                upstream_revision.clear();
            }
            MaskKind::Adjust {
                version,
                mask,
                feather,
                opacity,
                ..
            } => {
                crate::masks::validate_adjust(*version, mask, *feather, *opacity)
                    .map_err(|error| error.detail("mask", id))?;
                inputs.push(input("mask", &self.mask(mask)?));
                mask.clear();
            }
            MaskKind::Refine {
                version,
                mask,
                upstream_revision,
                offset,
                edge_radius,
            } => {
                crate::selection::validate_version(*version)
                    .map_err(|error| error.detail("mask", id))?;
                crate::selection::validate_refinement(*offset, *edge_radius)
                    .map_err(|error| error.detail("mask", id))?;
                inputs.push(input("mask", &self.mask(mask)?));
                mask.clear();
                if *edge_radius > 0 {
                    let upstream = self.revision(upstream_revision, RetainedRole::Mask(id))?;
                    inputs.push(input("edge_guide", &upstream));
                }
                upstream_revision.clear();
            }
            MaskKind::Raster {
                digest,
                width,
                height,
            } => {
                crate::masks::validate_raster(self.resources, id, digest, *width, *height)?;
            }
            _ => {}
        }
        let (kernel, operation) = match &kind {
            MaskKind::SampledColor { .. } => (KernelClass::Coverage, "sampled_color"),
            MaskKind::Adjust { feather: 1.., .. } => (KernelClass::Neighborhood, "feather_mask"),
            MaskKind::Refine { .. } => (KernelClass::Neighborhood, "refine_mask"),
            _ => (KernelClass::Coverage, "mask"),
        };
        let semantic = self.node(
            kernel,
            operation,
            inputs,
            self.grid,
            None,
            &(
                &mask.source_fingerprint,
                mask.source_to_frame,
                &mask.geometry,
                kind,
            ),
        );
        self.active_masks.remove(id);
        self.inputs.masks.insert(id.to_owned(), semantic.clone());
        Ok(semantic)
    }

    fn revision(&mut self, id: &str, role: RetainedRole<'_>) -> QResult<String> {
        if let Some(development) = self.inputs.retained.get(id) {
            return Ok(development.root.clone());
        }
        self.check_depth()?;
        if !self.active_revisions.insert(id.to_owned()) {
            return Err(match role {
                RetainedRole::Mask(_) => {
                    Error::new("mask_cycle", "A mask depends on its own developed pixels")
                }
                RetainedRole::Retouch(_) => Error::new(
                    "retouch_cycle",
                    "Retouch depends on its own developed pixels",
                ),
            })
            .map_err(|error| role.annotate(error, id));
        }
        let recipe: &Recipe = self.resources.recipes.get(id).ok_or_else(|| {
            let error = match role {
                RetainedRole::Mask(_) => Error::new(
                    "frame_mismatch",
                    "The mask needs its retained source revision",
                ),
                RetainedRole::Retouch(_) => Error::new(
                    "revision_not_found",
                    "The named working revision is unavailable",
                ),
            };
            role.annotate(error, id)
        })?;
        if recipe.source.fingerprint() != self.fingerprint {
            let error = match role {
                RetainedRole::Mask(_) => {
                    Error::new("frame_mismatch", "The mask source revision is incompatible")
                }
                RetainedRole::Retouch(_) => Error::new(
                    "source_mismatch",
                    "The named working revision belongs to a different source",
                ),
            };
            return Err(role.annotate(error, id));
        }
        let plan = recipe
            .resolve_plan()
            .map_err(|error| role.annotate(error, id))?;
        let development = self.development(plan)?;
        let root = development.root.clone();
        self.active_revisions.remove(id);
        self.inputs.retained.insert(id.to_owned(), development);
        Ok(root)
    }

    fn check_depth(&self) -> QResult<()> {
        if self.active_masks.len() + self.active_revisions.len() >= MAX_DEPENDENCY_DEPTH {
            return Err(Error::new(
                "dependency_limit",
                "The render dependency graph is too deep",
            ));
        }
        Ok(())
    }

    fn node(
        &mut self,
        kernel: KernelClass,
        operation: &str,
        inputs: Vec<GraphInput>,
        grid: PlanGrid,
        signal: Option<SignalState>,
        parameters: &impl Serialize,
    ) -> String {
        let id = digest_json(&(
            "quanta.semantic.v1",
            kernel,
            operation,
            &inputs,
            grid,
            signal,
            parameters,
        ));
        self.graph
            .nodes
            .entry(id.clone())
            .or_insert_with(|| GraphNode {
                id: id.clone(),
                kernel,
                operation: operation.to_owned(),
                inputs,
                grid,
                signal,
            });
        id
    }
}

fn input(role: &str, node: &str) -> GraphInput {
    GraphInput {
        role: role.to_owned(),
        node: node.to_owned(),
    }
}

fn action_key(semantic: &str, result_contract: &str) -> String {
    digest_json(&(
        "quanta.action.v1",
        semantic,
        "scalar-reference-exact-v1",
        env!("QUANTA_EXECUTION_NAMESPACE"),
        result_contract,
    ))
}

#[derive(Clone, Copy)]
enum RetainedRole<'a> {
    Mask(&'a str),
    Retouch(&'a Node),
}

impl RetainedRole<'_> {
    fn annotate(self, error: Error, revision: &str) -> Error {
        match self {
            Self::Mask(mask) => error.field("mask").detail("mask", mask),
            Self::Retouch(node) => error.field("params.sample_revision").node(&node.id),
        }
        .detail("revision", revision)
    }
}
