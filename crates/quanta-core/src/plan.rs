use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    Alpha, Baseline, CanvasGeometry, Error, GeometryStep, InputDomain, Node,
    OperationSignalContract, Recipe, Result, Stage, Transfer, operation, operation_masks,
    operations_geometry::{is_lens_operation, lens_calibration_digests, lens_calibration_pin_for},
    recipe::{duplicate_node, validate_id},
    retouch_sample_revision,
};

// Working buffers can use up to 32 bytes per pixel in a single allocation.
pub const MAX_IMAGE_PIXELS: u64 = isize::MAX as u64 / 32;

/// Intent survives a change of transfer function. Display-linear RGB remains display-referred.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SignalIntent {
    Sensor,
    Scene,
    Display,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Primaries {
    Srgb,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
pub enum WhitePoint {
    D65,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
pub struct SignalState {
    pub intent: SignalIntent,
    /// Camera samples have no standard RGB primaries or reference white.
    pub primaries: Option<Primaries>,
    pub white_point: Option<WhitePoint>,
    pub transfer: Transfer,
    pub alpha: Alpha,
}

impl SignalState {
    fn srgb(intent: SignalIntent, transfer: Transfer, alpha: Alpha) -> Self {
        Self {
            intent,
            primaries: Some(Primaries::Srgb),
            white_point: Some(WhitePoint::D65),
            transfer,
            alpha,
        }
    }

    pub(crate) fn camera() -> Self {
        Self {
            intent: SignalIntent::Sensor,
            primaries: None,
            white_point: None,
            transfer: Transfer::Linear,
            alpha: Alpha::None,
        }
    }

    pub(crate) fn working(domain: InputDomain) -> Self {
        match domain {
            InputDomain::DisplayReferred => Self::display(Transfer::Linear),
            InputDomain::Raw | InputDomain::SceneLinear => {
                Self::srgb(SignalIntent::Scene, Transfer::Linear, Alpha::Straight)
            }
        }
    }

    pub(crate) fn display(transfer: Transfer) -> Self {
        Self::srgb(SignalIntent::Display, transfer, Alpha::Straight)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GridSpace {
    Source,
    Canvas,
}

/// Full-resolution pixel grid, with continuous coordinates measured from its top-left edge.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
pub struct PlanGrid {
    pub space: GridSpace,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SignalConversion {
    /// Unassociate alpha and supply opaque alpha when the raster has no alpha channel.
    RasterToWorking,
    /// Normalize the selected RAW active area and demosaic if the source is mosaiced.
    SensorToCamera,
    /// Convert calibrated camera RGB through the pinned camera matrix into scene-linear sRGB.
    CameraToWorking,
    SrgbEncode,
    SrgbDecode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
pub enum ViewTransform {
    #[serde(rename = "srgb")]
    Srgb,
    #[serde(rename = "scene-clip-v1")]
    SceneClipV1,
    #[serde(rename = "raw-sdr-v1")]
    RawSdrV1,
    #[serde(rename = "filmic-rgb-v1")]
    FilmicRgbV1,
}

impl ViewTransform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Srgb => "srgb",
            Self::SceneClipV1 => "scene-clip-v1",
            Self::RawSdrV1 => "raw-sdr-v1",
            Self::FilmicRgbV1 => "filmic-rgb-v1",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Srgb => "Preserve display intent and bound RGB to the SDR display range.",
            Self::SceneClipV1 => "Map scene values to SDR by clamping each RGB channel to [0, 1].",
            Self::RawSdrV1 => concat!(
                "Use linear sRGB luminance Y = dot(RGB, [0.2126, 0.7152, 0.0722]). ",
                "Map Y <= 0 to black, preserve Y through 0.75, and roll off brighter ",
                "luminance with 0.75 + 0.25 * (Y - 0.75) / (Y - 0.50). Scale RGB by ",
                "the ratio of mapped to input luminance. For RGB outside [0, 1], ",
                "reduce chroma uniformly toward the mapped neutral until RGB fits."
            ),
            Self::FilmicRgbV1 => concat!(
                "Map log2 scene luminance with a smooth toe and shoulder around 18% gray. ",
                "Scale RGB by the luminance ratio and reduce highlight chroma. ",
                "Fit the result into linear sRGB at the mapped luminance."
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlanStepKind {
    Operation { node: Node, stage: Stage },
    Conversion { conversion: SignalConversion },
    Orient { orientation: u8 },
    View { transform: ViewTransform },
}

#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct PlanStep {
    #[serde(flatten)]
    pub kind: PlanStepKind,
    pub input: SignalState,
    pub output: SignalState,
    pub input_grid: PlanGrid,
    pub output_grid: PlanGrid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<GeometryStep>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub dependencies: BTreeSet<String>,
}

/// Validated recipe execution at full resolution with the default sRGB delivery route.
/// Render requests may apply a viewport or select working or linear output instead.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ResolvedPlan {
    pub renderer_version: String,
    /// State of the samples supplied by the decoder after any embedded ICC conversion.
    pub source: SignalState,
    pub working: SignalState,
    pub output: SignalState,
    pub source_grid: PlanGrid,
    pub output_grid: PlanGrid,
    pub view: ViewTransform,
    pub view_description: &'static str,
    pub steps: Vec<PlanStep>,
    /// Recipe-wide pins include color profiles and retained mask and revision data.
    pub dependencies: BTreeSet<String>,
    #[serde(skip)]
    #[schemars(skip)]
    pub recipe: Recipe,
    #[serde(skip)]
    #[schemars(skip)]
    pub geometry: CanvasGeometry,
}

impl Recipe {
    /// Resolves parameters, color states, geometry, and declared resource references.
    /// Document resource availability is checked by the store and renderer.
    pub fn resolve_plan(&self) -> Result<ResolvedPlan> {
        let mut recipe = self.clone();
        let (geometry, operations) = validate(&mut recipe, true)?;
        resolve(recipe, geometry, operations)
    }
}

pub(crate) struct ValidatedOperation {
    stage: Stage,
    contract: OperationSignalContract,
    geometry: Option<GeometryStep>,
    calibration: Option<String>,
}

pub(crate) fn validate(
    recipe: &mut Recipe,
    require_pins: bool,
) -> Result<(CanvasGeometry, Vec<ValidatedOperation>)> {
    let interpretation = &recipe.source.interpretation;
    let expected_baseline =
        Baseline::for_renderer(interpretation.domain, &recipe.renderer_version)?;
    if recipe.baseline != expected_baseline {
        return Err(Error::new(
            "renderer_unavailable",
            "The baseline working space or view is unavailable",
        )
        .field("baseline"));
    }
    let (width, height) = (interpretation.width, interpretation.height);
    if width == 0 || height == 0 {
        return Err(Error::new("invalid_source", "Invalid source dimensions")
            .field("source.interpretation"));
    }
    if interpretation.domain == InputDomain::Raw && interpretation.transfer != Transfer::Linear {
        return Err(Error::new(
            "invalid_source",
            "RAW sensor samples require a linear transfer",
        )
        .field("source.interpretation.transfer"));
    }
    pixel_count(width, height)?;
    let mut geometry = CanvasGeometry::oriented(width, height, interpretation.orientation)?;
    let mut operations = Vec::with_capacity(recipe.operations.len());
    let mut ids = BTreeSet::new();
    let mut previous = None;
    let mut used_calibrations = BTreeSet::new();
    for node in &mut recipe.operations {
        validate_id(&node.id)?;
        if !ids.insert(node.id.clone()) {
            return Err(duplicate_node(&node.id));
        }
        if node.mask.as_ref().is_some_and(|id| id.trim().is_empty()) {
            return Err(Error::new("invalid_parameter", "Mask ID must be nonempty")
                .field("mask")
                .node(&node.id));
        }
        let (stage, contract) =
            operation::normalize(node, interpretation.domain, &recipe.renderer_version)?;
        if stage == Stage::Demosaic && previous == Some(Stage::Demosaic) {
            return Err(Error::new(
                "invalid_order",
                "A recipe can contain only one demosaic operation",
            )
            .field("operations")
            .node(&node.id));
        }
        if stage == Stage::View && previous == Some(Stage::View) {
            return Err(Error::new(
                "invalid_order",
                "A recipe can contain only one display view",
            )
            .field("operations")
            .node(&node.id));
        }
        if previous.is_some_and(|previous| stage < previous) {
            return Err(
                Error::new("invalid_order", "Operation stage is out of order")
                    .field("operations")
                    .node(&node.id),
            );
        }
        previous = Some(stage);
        let calibration = if is_lens_operation(&node.kind) {
            lens_calibration_pin_for(node, width, height)?
                .map(|(profile, digest)| {
                    if require_pins && !recipe.dependencies.contains(&digest) {
                        return Err(Error::new(
                            "calibration_mismatch",
                            "The installed lens calibration does not match the pinned recipe",
                        )
                        .field("params.profile")
                        .node(&node.id)
                        .detail("profile", profile)
                        .detail("installed_digest", digest));
                    }
                    used_calibrations.insert(digest.clone());
                    Ok(digest)
                })
                .transpose()?
        } else {
            None
        };
        let previous_geometry_steps = geometry.map.steps.len();
        operation::validate_retouch_coordinates(node, width, height)?;
        geometry.apply(node)?;
        pixel_count(geometry.width, geometry.height).map_err(|error| error.node(&node.id))?;
        operations.push(ValidatedOperation {
            stage,
            contract,
            geometry: geometry.map.steps.get(previous_geometry_steps).cloned(),
            calibration,
        });
    }

    if !require_pins {
        for digest in lens_calibration_digests() {
            recipe.dependencies.remove(&digest);
        }
        recipe.dependencies.extend(used_calibrations);
    }
    if !geometry
        .map
        .is_valid(Some([geometry.width, geometry.height]))
    {
        return Err(
            Error::new("frame_mismatch", "The resolved geometry map is invalid")
                .field("operations"),
        );
    }
    Ok((geometry, operations))
}

pub fn pixel_count(width: u32, height: u32) -> Result<usize> {
    let count = u64::from(width) * u64::from(height);
    if !(1..=MAX_IMAGE_PIXELS).contains(&count) {
        return Err(Error::new(
            "unsupported_dimensions",
            "Pixel grid lies outside the supported dimensions",
        )
        .field("resolution")
        .detail("max_pixels", MAX_IMAGE_PIXELS));
    }
    Ok(count as usize)
}

fn resolve(
    recipe: Recipe,
    geometry: CanvasGeometry,
    operations: Vec<ValidatedOperation>,
) -> Result<ResolvedPlan> {
    let interpretation = &recipe.source.interpretation;
    let raw = interpretation.domain == InputDomain::Raw;
    let intent = if interpretation.domain == InputDomain::DisplayReferred {
        SignalIntent::Display
    } else {
        SignalIntent::Scene
    };
    let source = if raw {
        SignalState {
            intent: SignalIntent::Sensor,
            primaries: None,
            white_point: None,
            transfer: interpretation.transfer,
            alpha: interpretation.alpha,
        }
    } else {
        SignalState::srgb(intent, interpretation.transfer, interpretation.alpha)
    };
    let working = SignalState::working(interpretation.domain);
    let default_view = match interpretation.domain {
        InputDomain::Raw => ViewTransform::RawSdrV1,
        InputDomain::SceneLinear => ViewTransform::SceneClipV1,
        InputDomain::DisplayReferred => ViewTransform::Srgb,
    };
    let source_grid = PlanGrid {
        space: GridSpace::Source,
        width: interpretation.width,
        height: interpretation.height,
    };
    let orientation = &geometry.map.steps[0];
    let mut builder = PlanBuilder {
        signal: source,
        grid: source_grid,
        steps: Vec::new(),
    };
    let mut operations = recipe.operations.iter().zip(operations).peekable();

    if raw {
        if operations
            .peek()
            .is_some_and(|(_, op)| op.stage == Stage::Demosaic)
        {
            let (node, op) = operations.next().expect("checked demosaic");
            builder.operation(node, op)?;
        } else {
            builder.convert(SignalConversion::SensorToCamera, SignalState::camera());
        }
        while operations
            .peek()
            .is_some_and(|(_, operation)| operation.stage <= Stage::SensorRecovery)
        {
            let (node, operation) = operations.next().expect("checked operation");
            builder.operation(node, operation)?;
        }
        let profile_dependency = interpretation
            .profile
            .rsplit_once(':')
            .and_then(|(_, digest)| recipe.dependencies.get(digest))
            .cloned();
        builder.push(
            PlanStepKind::Conversion {
                conversion: SignalConversion::CameraToWorking,
            },
            working,
            GridSpace::Source,
            None,
            profile_dependency.into_iter().collect(),
        );
    } else {
        let straight = SignalState {
            alpha: Alpha::Straight,
            ..source
        };
        builder.convert(SignalConversion::RasterToWorking, straight);
        builder.transfer(working.transfer);
    }
    while operations
        .peek()
        .is_some_and(|(_, operation)| operation.stage < Stage::Projection)
    {
        let (node, operation) = operations.next().expect("checked operation");
        builder.operation(node, operation)?;
    }
    builder.orient(interpretation.orientation, orientation.clone());
    while operations
        .peek()
        .is_some_and(|(_, operation)| operation.stage < Stage::View)
    {
        let (node, operation) = operations.next().expect("checked operation");
        builder.operation(node, operation)?;
    }
    let view = if operations
        .peek()
        .is_some_and(|(_, operation)| operation.stage == Stage::View)
    {
        let (node, operation) = operations.next().expect("checked operation");
        builder.operation(node, operation)?;
        ViewTransform::FilmicRgbV1
    } else {
        builder.view(default_view);
        default_view
    };
    for (node, operation) in operations {
        builder.operation(node, operation)?;
    }
    builder.transfer(Transfer::Srgb);

    Ok(ResolvedPlan {
        renderer_version: recipe.renderer_version.clone(),
        source,
        working,
        output: builder.signal,
        source_grid,
        output_grid: builder.grid,
        view,
        view_description: view.description(),
        steps: builder.steps,
        dependencies: recipe.dependencies.clone(),
        recipe,
        geometry,
    })
}

struct PlanBuilder {
    signal: SignalState,
    grid: PlanGrid,
    steps: Vec<PlanStep>,
}

impl PlanBuilder {
    fn push(
        &mut self,
        kind: PlanStepKind,
        output: SignalState,
        grid_space: GridSpace,
        geometry: Option<GeometryStep>,
        dependencies: BTreeSet<String>,
    ) {
        let [width, height] = geometry
            .as_ref()
            .map_or([self.grid.width, self.grid.height], |step| step.output);
        let output_grid = PlanGrid {
            space: grid_space,
            width,
            height,
        };
        self.steps.push(PlanStep {
            kind,
            input: self.signal,
            output,
            input_grid: self.grid,
            output_grid,
            geometry,
            dependencies,
        });
        self.signal = output;
        self.grid = output_grid;
    }

    fn convert(&mut self, conversion: SignalConversion, output: SignalState) {
        self.push(
            PlanStepKind::Conversion { conversion },
            output,
            self.grid.space,
            None,
            BTreeSet::new(),
        );
    }

    fn transfer(&mut self, transfer: Transfer) {
        if transfer != self.signal.transfer {
            let conversion = match transfer {
                Transfer::Srgb => SignalConversion::SrgbEncode,
                Transfer::Linear => SignalConversion::SrgbDecode,
            };
            self.convert(
                conversion,
                SignalState {
                    transfer,
                    ..self.signal
                },
            );
        }
    }

    fn view(&mut self, transform: ViewTransform) {
        self.push(
            PlanStepKind::View { transform },
            SignalState {
                intent: SignalIntent::Display,
                ..self.signal
            },
            self.grid.space,
            None,
            BTreeSet::new(),
        );
    }

    fn orient(&mut self, orientation: u8, geometry: GeometryStep) {
        self.push(
            PlanStepKind::Orient { orientation },
            self.signal,
            GridSpace::Canvas,
            Some(geometry),
            BTreeSet::new(),
        );
    }

    fn operation(&mut self, node: &Node, operation: ValidatedOperation) -> Result<()> {
        if self.signal != operation.contract.input || self.grid.space != operation.contract.grid {
            return Err(Error::new(
                "invalid_signal",
                "The operation cannot use the signal or grid at this pipeline position",
            )
            .field("operations")
            .node(&node.id)
            .detail("expected", serde_json::json!(operation.contract))
            .detail("signal", serde_json::json!(self.signal))
            .detail("grid", serde_json::json!(self.grid)));
        }
        let dependencies = operation_masks(node)
            .map(str::to_owned)
            .chain(retouch_sample_revision(node).map(str::to_owned))
            .chain(operation.calibration)
            .collect();
        self.push(
            PlanStepKind::Operation {
                node: node.clone(),
                stage: operation.stage,
            },
            operation.contract.output,
            self.grid.space,
            operation.geometry,
            dependencies,
        );
        Ok(())
    }
}
