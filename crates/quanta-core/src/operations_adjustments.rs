use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    DOMAINS, OperationSchema, ParameterSchema, ParameterType, Stage, choice, integer, number,
    parameter_error,
};
use crate::{InputDomain, Node, Result};

pub(crate) const ADJUSTMENT_OPERATIONS: &[&str] = &[
    "highlight_reconstruction",
    "black_white_points",
    "tone_curve",
    "luminance_curve",
    "rgb_curves",
    "tone_equalizer",
    "dehaze",
    "contrast",
    "saturation",
    "hue",
    "hue_grade",
    "selective_color",
    "monochrome",
    "rgb_matrix",
    "denoise",
    "texture",
    "local_contrast",
    "film_grain",
    "highlight_diffusion",
    "blur",
    "clone",
    "heal",
    "remove",
    "repair",
    "mask_to_alpha",
];

const MAX_GUIDES: usize = 16;
const MAX_GUIDE_VERTICES: usize = 64;
const MAX_TOTAL_GUIDE_VERTICES: usize = 256;
const MAX_COLOR_ANCHORS: usize = 16;
const MIN_COLOR_RADIUS: f64 = 0.001;
const MAX_COLOR_RADIUS: f64 = 1.0;
const ANCHOR_RGB_LIMIT: f64 = 16.0;
const CURVE_UNITS: &str = "2 to 64 [input, output] pairs, each in [0, 1], ordered by input, with inputs 0 and 1 at the endpoints";
pub const MAX_REMOVE_DONOR_REGIONS: usize = 15;
pub const MAX_BLUR_SIGMA: f64 = 32.0;
pub const MIN_HEAL_SIGMA: f64 = 0.5;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveDonorRegion {
    pub target_mask: String,
    pub sampling_mask: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SelectiveColorAnchor {
    pub source: [f64; 3],
    pub target: [f64; 3],
    pub radius: f64,
}

pub(crate) fn adjustment_schema(kind: &str, version: u32) -> Option<OperationSchema> {
    if !(version == 1
        || matches!(
            kind,
            "remove" | "heal" | "hue_grade" | "denoise" | "highlight_reconstruction"
        ) && version == 2)
    {
        return None;
    }
    let (mut description, stage, mut neighborhood, mut parameters) = match kind {
        "highlight_reconstruction" if version == 2 => (
            "Estimate clipped RAW channels from neighboring unclipped camera colors and the surviving local channels. Preserve unsupported estimates and fully clipped detail.",
            Stage::SensorRecovery,
            "six full-resolution pixels in calibrated camera RGB; uses the original RAW clipping evidence",
            vec![
                choice(
                    "method",
                    "algorithm",
                    &["neighbor-color-v2"],
                    Some("neighbor-color-v2"),
                ),
                number(
                    "threshold",
                    "normalized calibrated RAW level",
                    0.5,
                    1.0,
                    Some(json!(0.99)),
                ),
                number("strength", "blend fraction", 0.0, 1.0, Some(json!(1))),
            ],
        ),
        "highlight_reconstruction" => (
            "Estimate clipped camera channels from the mean of the unclipped white-balanced channels before converting to working RGB.",
            Stage::SensorRecovery,
            "calibrated and demosaiced camera RGB sample",
            vec![
                choice("method", "algorithm", &["neutral-v1"], Some("neutral-v1")),
                number(
                    "threshold",
                    "normalized calibrated RAW level",
                    0.5,
                    1.0,
                    Some(json!(0.99)),
                ),
                number("strength", "blend fraction", 0.0, 1.0, Some(json!(1))),
            ],
        ),
        "mask_to_alpha" => (
            "Multiply straight alpha by the retained mask's fractional coverage. Optionally estimate and remove the original background color from partially selected pixels.",
            Stage::Detail,
            "point for alpha; searches for foreground and background samples within radius full-resolution source pixels when decontamination is enabled",
            vec![
                number(
                    "decontaminate",
                    "edge correction strength",
                    0.0,
                    1.0,
                    Some(json!(0)),
                ),
                integer(
                    "radius",
                    "full-resolution source pixels",
                    1.0,
                    16.0,
                    Some(6),
                ),
            ],
        ),
        "film_grain" => (
            "Add deterministic luminance grain on the full-resolution source grid. Size sets grain spacing in source pixels. Strength scales zero-mean grain with luminance-dependent amplitude. Reduced deliveries average the source pixels.",
            Stage::Detail,
            "coordinate-dependent point on the full-resolution source grid",
            vec![
                integer(
                    "seed",
                    "unsigned 32-bit seed",
                    0.0,
                    f64::from(u32::MAX),
                    Some(0),
                ),
                number(
                    "strength",
                    "grain amplitude fraction",
                    0.0,
                    1.0,
                    Some(json!(0.25)),
                ),
                number(
                    "size",
                    "full-resolution source pixels",
                    1.0,
                    32.0,
                    Some(json!(1)),
                ),
            ],
        ),
        "highlight_diffusion" => (
            "Spread light from bright areas into nearby darker pixels without blurring source detail. Use neutral diffusion for optical softness or warm diffusion for subtle halation.",
            Stage::Detail,
            "Gaussian support within three sigma in full-resolution source pixels on each axis; mask limits the receiving pixels",
            vec![
                number("strength", "blend fraction", 0.0, 1.0, Some(json!(0.2))),
                number(
                    "threshold",
                    "linear working luminance",
                    0.0,
                    16.0,
                    Some(json!(0.65)),
                ),
                number(
                    "sigma",
                    "full-resolution source pixels",
                    0.0,
                    MAX_BLUR_SIGMA,
                    Some(json!(3)),
                ),
                number(
                    "warmth",
                    "cool (-1) to warm (+1); zero is neutral",
                    -1.0,
                    1.0,
                    Some(json!(0)),
                ),
            ],
        ),
        "black_white_points" => (
            "Remap black and white levels to zero and one in working RGB without clipping.",
            Stage::Light,
            "point",
            vec![
                number("black", "working RGB", -16.0, 16.0, Some(json!(0))),
                number("white", "working RGB", -16.0, 16.0, Some(json!(1))),
            ],
        ),
        "tone_curve" | "luminance_curve" => (
            if kind == "luminance_curve" {
                "Interpolate a piecewise-linear curve on Rec.709 working luminance and scale RGB together. Use a neutral offset near zero luminance. Extend the endpoints with unit slope."
            } else {
                "Interpolate a piecewise-linear curve per working RGB channel. Extend the endpoints with unit slope."
            },
            Stage::Light,
            "point",
            vec![structured(
                "points",
                CURVE_UNITS,
                ParameterType::Curve,
                Some(json!([[0.0, 0.0], [1.0, 1.0]])),
            )],
        ),
        "rgb_curves" => (
            "Apply independent piecewise-linear curves to red, green, and blue in linear working RGB. Omitted channels are unchanged. Extend the endpoints with unit slope.",
            Stage::Light,
            "point",
            ["red", "green", "blue"]
                .map(|name| {
                    structured(
                        name,
                        CURVE_UNITS,
                        ParameterType::Curve,
                        Some(json!([[0.0, 0.0], [1.0, 1.0]])),
                    )
                })
                .into(),
        ),
        "tone_equalizer" => (
            "Dodge or burn a luminance band selected from an edge-aware scene-linear base. Apply the resulting gain to the original RGB so the edit retains fine local contrast and channel ratios. The middle half of the band receives the full adjustment, with smooth falloff to either edge.",
            Stage::Light,
            "edge-aware log-luminance base within radius full-resolution source pixels along each axis",
            vec![
                number("ev", "exposure stops", -4.0, 4.0, Some(json!(0))),
                number(
                    "center_ev",
                    "stops relative to 18% scene gray",
                    -16.0,
                    16.0,
                    Some(json!(-2)),
                ),
                number(
                    "width_ev",
                    "full tonal band width in stops",
                    0.5,
                    16.0,
                    Some(json!(4)),
                ),
                integer(
                    "radius",
                    "full-resolution source pixels",
                    1.0,
                    512.0,
                    Some(64),
                ),
                number(
                    "edge_ev",
                    "stop difference at which a filter tap is excluded",
                    0.125,
                    4.0,
                    Some(json!(0.75)),
                ),
            ],
        ),
        "dehaze" => (
            "Recover contrast from atmospheric haze with an image-wide light estimate and an edge-aware local transmission map. Protect dark colors from casts and keep transmission from bleeding across skylines. A mask controls the local blend while the light estimate uses visible samples across the source grid. Inspect the effective atmospheric light with explain and dehaze_node.",
            Stage::Light,
            "full source grid for automatic atmospheric light; separable transmission neighborhood with the stated radius along each axis",
            vec![
                number(
                    "amount",
                    "haze removal strength",
                    0.0,
                    1.0,
                    Some(json!(0.65)),
                ),
                ParameterSchema {
                    required: false,
                    minimum: Some(0.005),
                    maximum: Some(64.0),
                    ..structured(
                        "atmospheric_light",
                        "[red, green, blue] in linear working RGB, each in [0.005, 64]; omit or set null for automatic estimation",
                        ParameterType::RgbTriplet,
                        None,
                    )
                },
                integer(
                    "radius",
                    "full-resolution source pixels",
                    1.0,
                    64.0,
                    Some(16),
                ),
                number(
                    "minimum_transmission",
                    "minimum fraction of scene light reaching the camera",
                    0.1,
                    1.0,
                    Some(json!(0.25)),
                ),
                number(
                    "edge_protection",
                    "transmission smoothing suppression at strong color boundaries",
                    0.0,
                    1.0,
                    Some(json!(1)),
                ),
                number(
                    "shadow_protection",
                    "dark-region strength and chromaticity protection",
                    0.0,
                    1.0,
                    Some(json!(1)),
                ),
            ],
        ),
        "contrast" => (
            "Scale working RGB distances from the selected pivot without clipping.",
            Stage::Light,
            "point",
            vec![
                number("factor", "multiplier", 0.0, 4.0, Some(json!(1))),
                number("pivot", "working RGB", 0.0, 1.0, Some(json!(0.5))),
            ],
        ),
        "saturation" => (
            "Scale the distance of each working RGB channel from its weighted working RGB luma.",
            Stage::Light,
            "point",
            vec![number("factor", "multiplier", 0.0, 4.0, Some(json!(1)))],
        ),
        "hue" => (
            "Rotate chroma from R minus luma toward B minus luma by the stated degrees, preserving weighted working RGB luma.",
            Stage::Light,
            "point",
            vec![number("degrees", "degrees", -180.0, 180.0, Some(json!(0)))],
        ),
        "hue_grade" => (
            "Adjust hue and chroma in a feathered OKLCh hue range while holding OKLab lightness. Protect near-neutral colors.",
            Stage::Light,
            "point",
            vec![
                number(
                    "center_degrees",
                    "OKLCh degrees, stored from 0 inclusive to 360 exclusive",
                    -180.0,
                    360.0,
                    Some(json!(0)),
                ),
                number(
                    "width_degrees",
                    "full hue range width in degrees",
                    1.0,
                    360.0,
                    Some(json!(90)),
                ),
                number(
                    "shift_degrees",
                    "OKLCh degrees at full strength",
                    -180.0,
                    180.0,
                    Some(json!(0)),
                ),
                number(
                    "chroma_factor",
                    "chroma multiplier at full strength",
                    0.0,
                    4.0,
                    Some(json!(1)),
                ),
            ],
        ),
        "selective_color" => (
            "Remap sampled source colors toward target colors. Measure all anchor influences from the same input pixel using OKLab distance and blend their linear RGB shifts smoothly. Use matching source and target colors to hold a color. Protect near-neutrals and preserve alpha.",
            Stage::Light,
            "point",
            vec![
                structured(
                    "anchors",
                    &format!(
                        "Up to {MAX_COLOR_ANCHORS} objects with distinct source RGB triplets and a target RGB triplet, both in D65 linear working RGB with components in [-{ANCHOR_RGB_LIMIT}, {ANCHOR_RGB_LIMIT}], and a radius in [{MIN_COLOR_RADIUS}, {MAX_COLOR_RADIUS}] in OKLab distance. Each influence falls to zero at its radius."
                    ),
                    ParameterType::ColorAnchors,
                    Some(json!([])),
                ),
                number("strength", "blend fraction", 0.0, 1.0, Some(json!(1))),
            ],
        ),
        "monochrome" => (
            "Mix weighted working RGB channels and copy the result to all three channels.",
            Stage::Light,
            "point",
            [("red", 0.2126), ("green", 0.7152), ("blue", 0.0722)]
                .into_iter()
                .map(|(name, weight)| {
                    number(name, "channel weight", -2.0, 2.0, Some(json!(weight)))
                })
                .collect(),
        ),
        "rgb_matrix" => (
            "Multiply linear working RGB by a row-major 3 by 3 matrix, then blend by mask coverage. Supply a matrix or diagonal gains.",
            Stage::Light,
            "point",
            vec![
                structured(
                    "matrix",
                    "3 rows of 3 finite coefficients in RGB order, one row per output channel",
                    ParameterType::RgbMatrix,
                    Some(json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]])),
                ),
                ParameterSchema {
                    required: false,
                    ..structured(
                        "gains",
                        "3 finite diagonal multipliers [red, green, blue] stored as a matrix",
                        ParameterType::RgbGains,
                        None,
                    )
                },
            ],
        ),
        "denoise" if version == 1 => (
            "Blend with an alpha-weighted box average in working RGB. Exclude samples outside the source.",
            Stage::Detail,
            "square neighborhood in full-resolution source pixels",
            vec![
                choice(
                    "method",
                    "algorithm",
                    &["alpha-box-v1"],
                    Some("alpha-box-v1"),
                ),
                integer(
                    "radius",
                    "full-resolution source pixels",
                    1.0,
                    16.0,
                    Some(1),
                ),
                number("amount", "blend fraction", 0.0, 1.0, Some(json!(0))),
            ],
        ),
        "denoise" => (
            "Reduce fine luminance noise and color speckling independently. Local luminance and color differences limit smoothing across edges. Set either amount to zero to leave that component untouched.",
            Stage::Detail,
            "separable square neighborhood with the stated radius in full-resolution source pixels; excludes transparent samples",
            vec![
                integer("radius", "full-resolution source pixels", 1.0, 4.0, Some(2)),
                number("luminance", "blend fraction", 0.0, 1.0, Some(json!(0))),
                number("chroma", "blend fraction", 0.0, 1.0, Some(json!(0))),
                number(
                    "luma_threshold",
                    "edge cutoff in square-root-compressed working luminance",
                    0.005,
                    0.25,
                    Some(json!(0.035)),
                ),
                number(
                    "chroma_threshold",
                    "edge cutoff in compressed working color difference",
                    0.005,
                    0.25,
                    Some(json!(0.075)),
                ),
            ],
        ),
        "texture" => (
            "Accentuate or soften fine luminance detail such as pores, threads and leaf veins. Strong edges stop smoothing and very small differences get less boost. Preserves working RGB chromaticity away from zero luminance.",
            Stage::Detail,
            "edge-aware one-pixel luminance band in full-resolution source pixels; excludes transparent samples",
            vec![number(
                "amount",
                "signed fine-detail gain",
                -1.0,
                1.0,
                Some(json!(0)),
            )],
        ),
        "local_contrast" => (
            "Increase or reduce broad luminance contrast while keeping fine texture separate. Strong edges stop smoothing. Preserves working RGB chromaticity away from zero luminance.",
            Stage::Detail,
            "edge-aware luminance band between radii 3 and 31 in full-resolution source pixels; excludes transparent samples",
            vec![number(
                "amount",
                "signed broad-detail gain",
                -1.0,
                1.0,
                Some(json!(0)),
            )],
        ),
        "blur" => (
            "Soften linear working RGB with a separable Gaussian truncated at ceil(3 × sigma). Renormalize over in-bounds samples weighted by alpha, preserve destination alpha, and blend by mask coverage.",
            Stage::Detail,
            "square neighborhood in full-resolution source pixels; zero sigma is an identity",
            vec![number(
                "sigma",
                "Gaussian standard deviation in full-resolution source pixels",
                0.0,
                MAX_BLUR_SIGMA,
                Some(json!(2)),
            )],
        ),
        "clone" | "heal" => (
            if kind == "clone" {
                "Copy same-image working RGB using translated bilinear sampling and preserve destination alpha."
            } else {
                "Transfer same-image detail using translated bilinear sampling and a 3 by 3 alpha-weighted local mean."
            },
            Stage::Detail,
            "circular footprint in full-resolution source pixels; pixels outside the source are excluded",
            vec![
                structured(
                    "frame",
                    "observed frame ID or source for the unoriented source grid",
                    ParameterType::Text,
                    None,
                ),
                structured(
                    "source",
                    "[x, y] in the named frame, with first pixel center at [0.5, 0.5]",
                    ParameterType::Point,
                    None,
                ),
                structured(
                    "target",
                    "[x, y] in the named frame, with first pixel center at [0.5, 0.5]",
                    ParameterType::Point,
                    None,
                ),
                structured(
                    "sample_revision",
                    "retained revision ID for its developed working RGB or upstream for current pixels immediately before this node",
                    ParameterType::Text,
                    None,
                ),
                number(
                    "radius",
                    "full-resolution source pixels",
                    0.25,
                    1024.0,
                    None,
                ),
                number(
                    "feather",
                    "full-resolution source pixels",
                    0.0,
                    1024.0,
                    Some(json!(0)),
                ),
                number("amount", "blend fraction", 0.0, 1.0, Some(json!(1))),
            ],
        ),
        "remove" => (
            "Fill the required target mask from nearby source pixels. Sampling and protection masks constrain the fill, and guides follow structures through the target. Destination alpha is preserved.",
            Stage::Detail,
            "mask-defined neighborhood in full-resolution source pixels",
            vec![
                structured(
                    "frame",
                    "observed frame ID or source for the unoriented source grid",
                    ParameterType::Text,
                    Some(json!("source")),
                ),
                ParameterSchema {
                    required: false,
                    ..structured(
                        "sampling_mask",
                        "retained mask ID restricting eligible donor pixels",
                        ParameterType::Text,
                        None,
                    )
                },
                ParameterSchema {
                    required: false,
                    ..structured(
                        "protection_mask",
                        "retained mask ID protecting pixels from replacement and sampling",
                        ParameterType::Text,
                        None,
                    )
                },
                structured(
                    "guides",
                    &format!(
                        "up to {MAX_GUIDES} polylines of 2 to {MAX_GUIDE_VERTICES} [x, y] vertices, at most {MAX_TOTAL_GUIDE_VERTICES} vertices total in the named frame"
                    ),
                    ParameterType::Polylines,
                    Some(json!([])),
                ),
                number("grain", "texture strength", 0.0, 1.0, Some(json!(1))),
            ],
        ),
        "repair" => (
            "Reconstruct marked scratches and small spots by interpolating along nearby structures from unmarked pixels. Destination alpha is preserved.",
            Stage::Detail,
            "opposing directional samples within search_radius, with up to five additional source pixels for local texture",
            vec![
                integer(
                    "search_radius",
                    "maximum directional search in full-resolution source pixels",
                    2.0,
                    32.0,
                    Some(12),
                ),
                number("amount", "blend fraction", 0.0, 1.0, Some(json!(1))),
                number(
                    "grain",
                    "local texture compensation",
                    0.0,
                    1.0,
                    Some(json!(1)),
                ),
            ],
        ),
        _ => return None,
    };
    if kind == "hue_grade" && version == 2 {
        description = "Adjust hue, chroma, and lightness independently in a feathered OKLCh hue range. Protect near-neutral colors.";
        parameters.extend([
            number(
                "lightness_delta",
                "additive OKLab lightness at full strength",
                -1.0,
                1.0,
                Some(json!(0)),
            ),
            number(
                "feather_fraction",
                "fraction of half the hue range width used to fade each edge, from the outside in",
                0.01,
                1.0,
                Some(json!(1)),
            ),
        ]);
    }
    if kind == "remove" && version == 2 {
        parameters.push(ParameterSchema {
            required: false,
            ..structured(
                "donor_regions",
                &format!("Up to {MAX_REMOVE_DONOR_REGIONS} ordered objects with retained target_mask and sampling_mask IDs. The first target_mask with positive coverage overrides the global sampling_mask for that pixel."),
                ParameterType::DonorRegions,
                None,
            )
        });
    }
    if kind == "heal" && version == 2 {
        description = "Transfer the donor's chosen frequency band in working RGB while keeping the complementary target band and destination alpha. Low transfers the Gaussian-smoothed color and tone. High transfers the residual detail.";
        neighborhood = "circular target and translated donor footprints in full-resolution source pixels; alpha-weighted Gaussian support extends ceil(3 × sigma) beyond both footprints, with bilinear donor samples";
        parameters.extend([
            choice(
                "band",
                "frequency band to transfer",
                &["low", "high"],
                Some("high"),
            ),
            number(
                "sigma",
                "Gaussian separation standard deviation in full-resolution source pixels",
                MIN_HEAL_SIGMA,
                MAX_BLUR_SIGMA,
                Some(json!(3)),
            ),
        ]);
    }
    let raw = kind == "highlight_reconstruction";
    Some(OperationSchema {
        kind: kind.into(),
        version,
        description: description.into(),
        domains: match kind {
            "highlight_reconstruction" => vec![InputDomain::Raw],
            "tone_equalizer" => vec![InputDomain::SceneLinear, InputDomain::Raw],
            _ => DOMAINS.into(),
        },
        stage,
        supports_mask: !raw,
        neighborhood: neighborhood.into(),
        parameters,
        signal_contracts: Vec::new(),
    })
}

fn structured(
    name: &str,
    units: &str,
    kind: ParameterType,
    default: Option<Value>,
) -> ParameterSchema {
    ParameterSchema {
        name: name.into(),
        kind,
        units: units.into(),
        required: default.is_none(),
        minimum: None,
        maximum: None,
        multiple_of: None,
        values: Vec::new(),
        default,
    }
}

pub(super) fn normalize_point(
    value: &Value,
    minimum: f64,
    maximum: f64,
) -> std::result::Result<Value, String> {
    let array = value
        .as_array()
        .filter(|array| array.len() == 2)
        .ok_or("Expected a pair of coordinates")?;
    let value = |index: usize| normalize_coordinate(&array[index], minimum, maximum);
    Ok(json!([value(0)?, value(1)?]))
}

fn normalize_coordinate(
    value: &Value,
    minimum: f64,
    maximum: f64,
) -> std::result::Result<f64, String> {
    let number = value
        .as_f64()
        .filter(|value| (minimum..=maximum).contains(value))
        .ok_or_else(|| format!("Expected a finite coordinate in [{minimum}, {maximum}]"))?;
    Ok(if number == 0.0 { 0.0 } else { number })
}

pub(super) fn normalize_curve(value: &Value) -> std::result::Result<Value, String> {
    let points = value
        .as_array()
        .filter(|points| (2..=64).contains(&points.len()))
        .ok_or("Expected between 2 and 64 control points")?;
    let normalized = points
        .iter()
        .map(|point| normalize_point(point, 0.0, 1.0))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let x = |point: &Value| point[0].as_f64().expect("normalized point");
    if x(&normalized[0]) != 0.0 || x(normalized.last().expect("nonempty curve")) != 1.0 {
        return Err("Curve inputs must begin at zero and end at one".into());
    }
    if normalized
        .windows(2)
        .any(|points| x(&points[0]) >= x(&points[1]))
    {
        return Err("Curve inputs must increase strictly".into());
    }
    Ok(Value::Array(normalized))
}

pub(super) fn normalize_color_anchors(value: &Value) -> std::result::Result<Value, String> {
    let anchors = value
        .as_array()
        .filter(|anchors| anchors.len() <= MAX_COLOR_ANCHORS)
        .ok_or_else(|| format!("Expected an array of up to {MAX_COLOR_ANCHORS} color anchors"))?;
    let mut normalized = Vec::with_capacity(anchors.len());
    for (index, value) in anchors.iter().enumerate() {
        let mut anchor = SelectiveColorAnchor::deserialize(value)
            .map_err(|error| format!("Invalid color anchor {index}: {error}"))?;
        for channel in anchor.source.iter_mut().chain(&mut anchor.target) {
            if !(-ANCHOR_RGB_LIMIT..=ANCHOR_RGB_LIMIT).contains(channel) {
                return Err(format!(
                    "Color anchor {index} needs finite RGB components in [-{ANCHOR_RGB_LIMIT}, {ANCHOR_RGB_LIMIT}]"
                ));
            }
            if *channel == 0.0 {
                *channel = 0.0;
            }
        }
        if !(MIN_COLOR_RADIUS..=MAX_COLOR_RADIUS).contains(&anchor.radius) {
            return Err(format!(
                "Color anchor {index} needs a radius in [{MIN_COLOR_RADIUS}, {MAX_COLOR_RADIUS}]"
            ));
        }
        normalized.push(anchor);
    }
    normalized.sort_by(|left, right| {
        left.source
            .partial_cmp(&right.source)
            .expect("finite anchor colors")
    });
    if normalized
        .windows(2)
        .any(|pair| pair[0].source == pair[1].source)
    {
        return Err("Color anchors must have distinct source colors".into());
    }
    Ok(json!(normalized))
}

/// Validates and canonicalizes removal guide geometry before resolving its frame.
pub fn normalize_remove_guides(value: &Value) -> std::result::Result<Value, String> {
    let guides = value
        .as_array()
        .filter(|guides| guides.len() <= MAX_GUIDES)
        .ok_or_else(|| format!("Expected an array of up to {MAX_GUIDES} guide polylines"))?;
    let mut total_vertices = 0;
    let mut normalized = Vec::with_capacity(guides.len());
    for guide in guides {
        let vertices = guide
            .as_array()
            .filter(|vertices| (2..=MAX_GUIDE_VERTICES).contains(&vertices.len()))
            .ok_or_else(|| {
                format!("Expected 2 to {MAX_GUIDE_VERTICES} vertices per guide polyline")
            })?;
        total_vertices += vertices.len();
        if total_vertices > MAX_TOTAL_GUIDE_VERTICES {
            return Err(format!(
                "Expected at most {MAX_TOTAL_GUIDE_VERTICES} guide vertices total"
            ));
        }
        let guide = vertices
            .iter()
            .map(|point| normalize_point(point, 0.0, f64::from(u32::MAX)))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        normalized.push(Value::Array(guide));
    }
    Ok(Value::Array(normalized))
}

pub(super) fn normalize_remove_donor_regions(value: &Value) -> std::result::Result<Value, String> {
    let regions = value
        .as_array()
        .filter(|regions| regions.len() <= MAX_REMOVE_DONOR_REGIONS)
        .ok_or_else(|| {
            format!("Expected an array of up to {MAX_REMOVE_DONOR_REGIONS} donor regions")
        })?;
    for (index, value) in regions.iter().enumerate() {
        let region = RemoveDonorRegion::deserialize(value)
            .map_err(|error| format!("Invalid donor region {index}: {error}"))?;
        if region.target_mask.trim().is_empty() || region.sampling_mask.trim().is_empty() {
            return Err(format!(
                "Donor region {index} needs nonempty target_mask and sampling_mask IDs"
            ));
        }
    }
    Ok(value.clone())
}

pub(super) fn normalize_adjustment(node: &mut Node) -> Result<()> {
    if node.kind == "dehaze"
        && node
            .params
            .get("atmospheric_light")
            .is_some_and(Value::is_null)
    {
        node.params.remove("atmospheric_light");
    }
    if node.kind == "rgb_matrix"
        && let Some(gains) = node.params.get("gains")
    {
        if node.params.contains_key("matrix") {
            return Err(parameter_error(
                &node.id,
                "gains",
                "Supply either matrix or gains",
            ));
        }
        let [r, g, b] = <[f64; 3]>::deserialize(gains)
            .ok()
            .filter(|gains| gains.iter().all(|gain| gain.is_finite()))
            .ok_or_else(|| parameter_error(&node.id, "gains", "Expected 3 finite RGB gains"))?;
        node.params.remove("gains");
        node.params.insert(
            "matrix".into(),
            json!([[r, 0.0, 0.0], [0.0, g, 0.0], [0.0, 0.0, b]]),
        );
    }
    if node.kind == "remove" {
        for name in ["sampling_mask", "protection_mask"] {
            if node.params.get(name).is_some_and(Value::is_null) {
                node.params.remove(name);
            }
        }
        if node
            .params
            .get("donor_regions")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            node.params.remove("donor_regions");
        }
    }
    Ok(())
}

pub(super) fn normalize_rgb_matrix(value: &Value) -> std::result::Result<Value, String> {
    let matrix = <[[f64; 3]; 3]>::deserialize(value)
        .ok()
        .filter(|matrix| matrix.iter().flatten().all(|value| value.is_finite()))
        .ok_or("Expected a 3 by 3 matrix of finite RGB coefficients")?;
    Ok(json!(matrix.map(|row| row.map(|value| if value == 0.0 {
        0.0
    } else {
        value
    }))))
}

pub(super) fn validate_adjustment(node: &mut Node) -> Result<()> {
    let numeric = |field: &str| {
        node.params[field]
            .as_f64()
            .expect("normalized numeric parameter")
    };
    match node.kind.as_str() {
        "black_white_points" if numeric("white") - numeric("black") < 0.000_001 => {
            return Err(parameter_error(
                &node.id,
                "white",
                "The white point must exceed the black point by at least 0.000001",
            ));
        }
        "clone" | "heal" if numeric("feather") > numeric("radius") => {
            return Err(parameter_error(
                &node.id,
                "feather",
                "Feather must be no greater than radius",
            ));
        }
        "hue_grade" => {
            let center = numeric("center_degrees").rem_euclid(360.0);
            let center = if center == 360.0 { 0.0 } else { center };
            node.params.insert("center_degrees".into(), json!(center));
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn validate_retouch_coordinates(node: &Node, width: u32, height: u32) -> Result<()> {
    if !matches!(node.kind.as_str(), "clone" | "heal" | "remove") {
        return Ok(());
    }
    if node.params["frame"].as_str() != Some("source") {
        return Err(parameter_error(
            &node.id,
            "frame",
            "Retouch points must be resolved to the source frame",
        ));
    }
    if node.kind == "remove" {
        let guides = node.params["guides"].as_array().expect("normalized guides");
        for (guide_index, guide) in guides.iter().enumerate() {
            for (vertex_index, point) in guide
                .as_array()
                .expect("normalized guide")
                .iter()
                .enumerate()
            {
                if point_outside(point, width, height) {
                    return Err(parameter_error(
                        &node.id,
                        "guides",
                        "Guide vertex lies outside the full-resolution source frame",
                    )
                    .detail("guide_index", guide_index)
                    .detail("vertex_index", vertex_index)
                    .detail("source_width", width)
                    .detail("source_height", height));
                }
            }
        }
        return Ok(());
    }
    for name in ["source", "target"] {
        if point_outside(&node.params[name], width, height) {
            return Err(parameter_error(
                &node.id,
                name,
                "Retouch point lies outside the full-resolution source frame",
            )
            .detail("source_width", width)
            .detail("source_height", height));
        }
    }
    Ok(())
}

fn point_outside(point: &Value, width: u32, height: u32) -> bool {
    let x = point[0].as_f64().expect("normalized x coordinate");
    let y = point[1].as_f64().expect("normalized y coordinate");
    x >= f64::from(width) || y >= f64::from(height)
}

/// A retained recipe that supplies same-source working pixels to this retouch node.
pub fn retouch_sample_revision(node: &Node) -> Option<&str> {
    if matches!(node.kind.as_str(), "clone" | "heal") {
        node.params
            .get("sample_revision")?
            .as_str()
            .filter(|revision| *revision != "upstream")
    } else {
        None
    }
}
