use quanta_core::{Edit, Node};
use quanta_render::{MeasureSpec, MeasureStage, OutputProfile, RenderSpec, linear_srgb_luminance};
use quanta_store::{Manifest, Store};
use serde_json::json;

use crate::{
    Error, NeutralPatchRequest, NeutralPatchResult, NeutralPatchSample, Result, Service,
    evaluation::Work,
};

impl Service {
    pub fn neutral_patch(&self, request: NeutralPatchRequest) -> Result<NeutralPatchResult> {
        if request.region.is_some() == request.point.is_some() {
            return Err(Error::new(
                "invalid_request",
                "Supply exactly one neutral patch region or point",
            )
            .field("region"));
        }
        let (store, mut manifest) = self.open_snapshot(&request.document)?;
        let mut settings = RenderSpec::default();
        if let Some(id) = request.frame.as_deref() {
            let frame = manifest.frame(id)?;
            let mismatch = || {
                Error::new(
                    "frame_mismatch",
                    "The retained frame does not match this revision or lacks render settings",
                )
                .field("frame")
                .detail("frame", id)
            };
            if frame.revision != request.revision {
                return Err(mismatch());
            }
            let retained = manifest.frame_settings.get(id).ok_or_else(mismatch)?;
            settings = serde_json::from_value(retained.clone()).map_err(|_| mismatch())?;
        }
        settings.profile = OutputProfile::Working;
        settings.overlay = None;
        settings.coverage = None;
        let measurement = MeasureSpec {
            stage: MeasureStage::Working,
            mask: Some(request.mask.clone()),
            region: request.region,
            point: request.point,
            bins: 1,
            percentiles: Vec::new(),
            ..Default::default()
        };
        let sample = PatchSampling {
            service: self,
            store: &store,
            settings: &settings,
            measurement: &measurement,
        };
        let before = sample.measure(&manifest, &request.revision)?;
        if before.rgb.iter().any(|&value| value <= 0.0) {
            return Err(Error::new(
                "invalid_neutral_patch",
                "Choose an expected neutral patch with positive means in all three channels",
            )
            .field(patch_field(&measurement)));
        }
        let gains = before.rgb.map(|value| before.luminance / value);
        let edit = Edit::Insert {
            node: Node {
                id: request.node_id.unwrap_or_else(|| "local_color_cast".into()),
                kind: "rgb_matrix".into(),
                version: 1,
                mask: Some(request.mask.clone()),
                params: [("gains".into(), json!(gains))].into(),
            },
            after: None,
        };
        let candidate = manifest.candidate(&request.revision, std::slice::from_ref(&edit))?;
        let candidate_id = candidate.id.clone();
        manifest.revisions.insert(candidate_id.clone(), candidate);
        let after = sample.measure(&manifest, &candidate_id)?;
        Ok(NeutralPatchResult {
            revision: request.revision,
            mask: request.mask,
            before,
            after,
            edit,
        })
    }
}

struct PatchSampling<'a> {
    service: &'a Service,
    store: &'a Store,
    settings: &'a RenderSpec,
    measurement: &'a MeasureSpec,
}

impl PatchSampling<'_> {
    fn measure(&self, manifest: &Manifest, revision: &str) -> Result<NeutralPatchSample> {
        let evaluation = self.service.evaluation_for(
            self.store,
            manifest,
            &[revision],
            self.settings,
            self.measurement.mask.as_deref(),
            Work::Measure(self.measurement),
        )?;
        let rendered = evaluation.render(revision, self.settings)?;
        let measurement = evaluation
            .measure(&rendered, self.measurement)
            .map_err(|error| match error.field.as_deref() {
                Some("measurement.region") => error.field("region"),
                Some("measurement.point") => error.field("point"),
                Some("measurement.mask") => error.field("mask"),
                _ => error,
            })?;
        let [Some(red), Some(green), Some(blue)] = measurement.channels.map(|channel| channel.mean)
        else {
            return Err(Error::new(
                "invalid_neutral_patch",
                "The patch has no visible samples inside the correction mask",
            )
            .field(patch_field(self.measurement)));
        };
        let rgb = [red, green, blue];
        Ok(NeutralPatchSample {
            rgb,
            luminance: linear_srgb_luminance(rgb),
            weight: measurement.weight,
        })
    }
}

fn patch_field(measurement: &MeasureSpec) -> &'static str {
    if measurement.point.is_some() {
        "point"
    } else {
        "region"
    }
}
