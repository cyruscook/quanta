//! Source-grid preparation and output mapping for the local generative repair model.

use std::path::PathBuf;

use quanta_core::{
    Affine, Error, Frame, InputDomain, Rect, RepairPatch, Result, repair_input_key, sha256,
};
use quanta_render::{
    OutputProfile, RenderSpec, Rendered, RepairWindow, TextureAxis, TexturePeriod, linear_to_srgb,
    repair_texture_period, srgb_to_linear,
};
use quanta_store::Manifest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::repair_candidate::{RepairProvenance, RepairRequest, RepairResult, publish};

pub const EDGE: usize = 256;
const PIXELS: usize = EDGE * EDGE;
pub const MODEL: &str = "quanta-migan-places2";
pub const REVISION: &str = "1";
pub const GRAPH: &str = "repair.onnx";
pub const DIGEST: &str = "3cd5bb0789b1026c3ba94bc437aa8941283f2289767ff4e50c19477c45b61474";
pub const MANIFEST: &str =
    include_str!("../../../packaging/model-packs/quanta-migan-places2/manifest.json");

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GenerateRepairRequest {
    pub document: PathBuf,
    pub revision: String,
    pub mask: String,
    pub id: String,
    /// Bounding rectangle selected for repair in the mask’s native-scale frame.
    pub target: Rect,
    #[serde(default = "strength")]
    #[schemars(range(min = 0, max = 1))]
    pub strength: f64,
    pub idempotency_key: Option<String>,
}

fn strength() -> f64 {
    1.0
}

fn retained_request(request: &GenerateRepairRequest) -> RepairRequest {
    RepairRequest {
        revision: request.revision.clone(),
        mask: request.mask.clone(),
        id: request.id.clone(),
        strength: request.strength,
        idempotency_key: request.idempotency_key.clone(),
    }
}

fn preprocessing(request: &GenerateRepairRequest) -> String {
    format!(
        "native-context-mask-v1:{}",
        quanta_core::digest_json(&request.target)
    )
}

pub fn existing_result(
    manifest: &Manifest,
    request: &GenerateRepairRequest,
) -> Result<Option<RepairResult>> {
    let frame = &manifest.mask(&request.mask)?.frame;
    crate::repair_candidate::existing_result(
        manifest,
        &retained_request(request),
        frame,
        &preprocessing(request),
        None,
    )
}

pub struct RepairPlan {
    frame: Frame,
    window: RepairWindow,
    source_rect: Rect,
    to_source: Affine,
    input_key: String,
    pub image_spec: RenderSpec,
    pub mask_spec: RenderSpec,
}

pub fn plan(manifest: &Manifest, request: &GenerateRepairRequest) -> Result<RepairPlan> {
    let revision = manifest.revision(&request.revision)?;
    let mask = manifest.mask(&request.mask)?;
    let frame = manifest.frame(&mask.frame)?.clone();
    let geometry = revision.recipe.resolve_plan()?.geometry;
    let [a, b, c, d, e, f] = frame.source_to_frame.ok_or_else(unsupported_frame)?;
    if revision.recipe.source.interpretation.domain != InputDomain::DisplayReferred
        || frame.revision != request.revision
        || frame.source_fingerprint != revision.recipe.source.fingerprint()
        || (frame.full_width, frame.full_height) != (geometry.width, geometry.height)
        || !request.target.fits(frame.width, frame.height)
        || ![a, b, d, e]
            .into_iter()
            .all(|value| [-1.0, 0.0, 1.0].contains(&value))
        || a * a + d * d != 1.0
        || b * b + e * e != 1.0
        || (a * e - b * d).abs() != 1.0
        || c.fract() != 0.0
        || f.fract() != 0.0
    {
        return Err(unsupported_frame());
    }
    let full_target = Rect {
        x: request.target.x + frame.region.x,
        y: request.target.y + frame.region.y,
        ..request.target
    };
    let window = RepairWindow::new(
        full_target,
        frame.full_width,
        frame.full_height,
        EDGE as u32,
        24,
    )?;
    let [x, y] = window.origin;
    let left = x.max(0) as u32;
    let top = y.max(0) as u32;
    let right = (x + EDGE as i64).min(i64::from(frame.full_width)) as u32;
    let bottom = (y + EDGE as i64).min(i64::from(frame.full_height)) as u32;
    let region = Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    };
    let to_source = Affine([a, b, c, d, e, f])
        .inverse()
        .ok_or_else(unsupported_frame)?;
    let bounds = [
        to_source.point([f64::from(request.target.x), f64::from(request.target.y)]),
        to_source.point([
            f64::from(request.target.x + request.target.width),
            f64::from(request.target.y + request.target.height),
        ]),
    ];
    let source_rect = Rect {
        x: bounds[0][0].min(bounds[1][0]) as u32,
        y: bounds[0][1].min(bounds[1][1]) as u32,
        width: (bounds[1][0] - bounds[0][0]).abs() as u32,
        height: (bounds[1][1] - bounds[0][1]).abs() as u32,
    };
    let source = &revision.recipe.source.interpretation;
    if !source_rect.fits(source.width, source.height) {
        return Err(unsupported_frame());
    }
    let image_spec = RenderSpec {
        region: Some(region),
        profile: OutputProfile::Working,
        ..RenderSpec::default()
    };
    let mask_spec = RenderSpec {
        region: Some(full_target),
        coverage: Some(request.mask.clone()),
        ..RenderSpec::default()
    };
    Ok(RepairPlan {
        frame,
        window,
        source_rect,
        to_source,
        input_key: repair_input_key(&revision.recipe, None)?,
        image_spec,
        mask_spec,
    })
}

fn unsupported_frame() -> Error {
    Error::new(
        "frame_mismatch",
        "Repair requires a mask on the native-scale orthogonal display frame of this revision",
    )
    .field("mask")
}

pub struct PreparedRepair {
    plan: RepairPlan,
    coverage: Vec<f32>,
    pub tensor: Vec<f32>,
    pub period: Option<TexturePeriod>,
    input_digest: String,
}

pub fn prepare(plan: RepairPlan, image: &Rendered, coverage: &Rendered) -> Result<PreparedRepair> {
    let region = plan.image_spec.region.expect("repair context region");
    let target = plan.mask_spec.region.expect("repair mask region");
    for (result, expected) in [(&image, region), (&coverage, target)] {
        if result.frame.region != expected
            || result.frame.revision != plan.frame.revision
            || result.frame.source_fingerprint != plan.frame.source_fingerprint
            || result.pixels.len() != expected.width as usize * expected.height as usize
        {
            return Err(unsupported_frame());
        }
    }
    let coverage: Vec<_> = coverage.pixels.iter().map(|pixel| pixel[0]).collect();
    if coverage.iter().all(|&sample| sample == 0.0) {
        return Err(Error::new(
            "invalid_parameter",
            "The target rectangle has no repair coverage",
        )
        .field("target"));
    }
    let mut tensor = vec![0.0; 4 * PIXELS];
    let [x0, y0] = plan.window.origin;
    for y in 0..EDGE {
        for x in 0..EDGE {
            let xx = x0 + x as i64;
            let yy = y0 + y as i64;
            let i = y * EDGE + x;
            let masked = xx >= i64::from(target.x)
                && yy >= i64::from(target.y)
                && xx < i64::from(target.x + target.width)
                && yy < i64::from(target.y + target.height)
                && coverage[(yy - i64::from(target.y)) as usize * target.width as usize
                    + (xx - i64::from(target.x)) as usize]
                    > 0.0;
            tensor[i] = if masked { -0.5 } else { 0.5 };
            if masked {
                continue;
            }
            let px = xx.clamp(i64::from(region.x), i64::from(region.x + region.width - 1)) as u32
                - region.x;
            let py = yy.clamp(i64::from(region.y), i64::from(region.y + region.height - 1)) as u32
                - region.y;
            let value = image.pixels[(py * region.width + px) as usize];
            if value[3] > 0.0 {
                for channel in 0..3 {
                    tensor[(channel + 1) * PIXELS + i] = 2.0
                        * (linear_to_srgb(value[channel].clamp(0.0, 1.0)) * 255.0).round()
                        / 255.0
                        - 1.0;
                }
            } else {
                for channel in 0..3 {
                    tensor[(channel + 1) * PIXELS + i] = -1.0;
                }
            }
        }
    }
    let bytes: Vec<_> = tensor
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let input_digest = sha256(&bytes);
    let period = repair_texture_period(&tensor).filter(|period| {
        target_points(plan.window.target_in_window)
            .zip(&coverage)
            .all(|([x, y], &mask)| mask == 0.0 || !donors(x, y, *period, &tensor).is_empty())
    });
    Ok(PreparedRepair {
        plan,
        coverage,
        tensor,
        period,
        input_digest,
    })
}

fn target_points(region: Rect) -> impl Iterator<Item = [usize; 2]> {
    (region.y..region.y + region.height).flat_map(move |y| {
        (region.x..region.x + region.width).map(move |x| [x as usize, y as usize])
    })
}

fn donors(x: usize, y: usize, period: TexturePeriod, tensor: &[f32]) -> Vec<usize> {
    let (position, offset) = match period.axis {
        TextureAxis::Rows => (y, EDGE),
        TextureAxis::Columns => (x, 1),
    };
    let base = y * EDGE + x;
    [
        position
            .checked_sub(period.pixels)
            .map(|_| base - period.pixels * offset),
        (position + period.pixels < EDGE).then_some(base + period.pixels * offset),
    ]
    .into_iter()
    .flatten()
    .filter(|&i| tensor[i] > 0.0)
    .collect()
}

impl PreparedRepair {
    pub fn publish(
        self,
        manifest: &mut Manifest,
        request: &GenerateRepairRequest,
        generated: Option<&[f32]>,
        runtime: String,
    ) -> Result<RepairResult> {
        let sampled = self.period.is_some();
        if !sampled
            && !generated.is_some_and(|values| {
                values.len() == 3 * PIXELS && values.iter().all(|value| value.is_finite())
            })
        {
            return Err(Error::new(
                "inference_failed",
                "MI-GAN returned an invalid repair tensor",
            ));
        }
        let target = self.plan.mask_spec.region.expect("target region");
        let source = self.plan.source_rect;
        let mut patch = vec![([0.0; 3], 0.0); source.width as usize * source.height as usize];
        for (index, ([x, y], coverage)) in target_points(self.plan.window.target_in_window)
            .zip(self.coverage)
            .enumerate()
        {
            if coverage == 0.0 {
                continue;
            }
            let donor = self.period.map(|period| donors(x, y, period, &self.tensor));
            let rgb = std::array::from_fn(|channel| {
                let value = if let Some(donor) = &donor {
                    donor
                        .iter()
                        .map(|&point| self.tensor[(channel + 1) * PIXELS + point])
                        .sum::<f32>()
                        / donor.len() as f32
                } else {
                    generated.expect("verified output")[channel * PIXELS + y * EDGE + x]
                };
                srgb_to_linear((value.clamp(-1.0, 1.0) + 1.0) * 0.5)
            });
            let px = request.target.x + (index as u32 % target.width);
            let py = request.target.y + (index as u32 / target.width);
            let [sx, sy] = self
                .plan
                .to_source
                .point([f64::from(px) + 0.5, f64::from(py) + 0.5]);
            let local =
                (sy.floor() as u32 - source.y) * source.width + (sx.floor() as u32 - source.x);
            patch[local as usize] = (rgb, coverage);
        }
        let bytes = RepairPatch::encode(source, &self.plan.input_key, patch)?;
        let receipt_request = retained_request(request);
        let method = if sampled {
            "periodic-neighbor-sampling-v1"
        } else {
            "migan-places2-256-v1"
        };
        let provenance = RepairProvenance {
            model: method.into(),
            graph_sha256: if sampled {
                sha256(method.as_bytes())
            } else {
                DIGEST.into()
            },
            runtime,
            preprocessing: preprocessing(request),
            model_input_sha256: self.input_digest,
        };
        publish(
            manifest,
            &receipt_request,
            &self.plan.frame,
            &RenderSpec::default(),
            bytes,
            provenance,
        )
    }
}
