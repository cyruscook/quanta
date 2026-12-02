use std::{env, path::PathBuf};

use quanta_core::{Error, Result};

use crate::{
    CpuSession, load_pack_files, open_cpu_session,
    portrait::{
        PORTRAIT_MODEL_ID, PortraitInference, PortraitLandmarks, portrait_coverage, portrait_crops,
        portrait_detail_input, portrait_has_support, portrait_inputs, portrait_pack_manifest,
    },
    run_cpu_f32, run_cpu_f32_many,
};

pub struct PortraitInstallation {
    pub runtime: PathBuf,
    pub directory: PathBuf,
}

impl PortraitInstallation {
    pub fn from_env() -> Option<Self> {
        let runtime = PathBuf::from(env::var_os("QUANTA_ONNXRUNTIME_LIBRARY")?);
        let root = PathBuf::from(env::var_os("QUANTA_MODEL_PACKS_DIR")?);
        let pack = portrait_pack_manifest();
        let directory = root.join(&pack.id).join(&pack.revision);
        directory.is_dir().then_some(Self { runtime, directory })
    }

    pub fn verify(&self) -> Result<()> {
        if !self.runtime.is_file() {
            return Err(
                Error::new("model_unavailable", "ONNX Runtime CPU library is missing")
                    .field("model")
                    .detail("model", PORTRAIT_MODEL_ID)
                    .retryable(true),
            );
        }
        load_pack_files(portrait_pack_manifest(), &self.directory)?;
        Ok(())
    }

    pub fn open(self) -> Result<NativePortrait> {
        let pack = portrait_pack_manifest();
        let assets = load_pack_files(pack, &self.directory)?;
        let session = |graph| open_cpu_session(&self.runtime, pack, &assets, graph);
        Ok(NativePortrait {
            segmenter: session("selfie-multiclass.onnx")?,
            person: session("selfie-general.onnx")?,
            detector: session("face-detector.onnx")?,
            landmarker: session("face-landmarks.onnx")?,
        })
    }
}

pub struct NativePortrait {
    segmenter: CpuSession,
    person: CpuSession,
    detector: CpuSession,
    landmarker: CpuSession,
}

impl NativePortrait {
    pub fn infer(
        &mut self,
        width: u32,
        height: u32,
        rgb8: &[u8],
        face_point: [f64; 2],
    ) -> Result<PortraitInference> {
        let inputs = portrait_inputs(width, height, rgb8)?;
        let (_, logits) = run_cpu_f32(
            &mut self.segmenter,
            "input_29",
            &[1, 256, 256, 3],
            inputs.segmenter,
            "Identity",
        )?;
        let (_, alphas) = run_cpu_f32(
            &mut self.person,
            "pixel_values",
            &[1, 3, 256, 256],
            inputs.person,
            "alphas",
        )?;
        let mut detect = |pixels, detail| {
            let [(_, regressors), (_, confidences)] = run_cpu_f32_many(
                &mut self.detector,
                "input",
                &[1, 128, 128, 3],
                pixels,
                ["regressors", "classificators"],
            )?;
            portrait_crops(width, height, rgb8, &regressors, &confidences, detail)
        };
        let mut crops = detect(inputs.detector, None)?;
        if crops.is_empty() && portrait_has_support(&logits)? {
            let detail = portrait_detail_input(width, height, rgb8, face_point)?;
            crops = detect(detail, Some(face_point))?;
        }
        let mut landmarks = Vec::with_capacity(crops.len());
        for crop in crops {
            let [(_, coordinates), (_, presence)] = run_cpu_f32_many(
                &mut self.landmarker,
                "input_12",
                &[1, 256, 256, 3],
                crop.pixels,
                ["Identity", "Identity_1"],
            )?;
            let [presence_logit] = presence[..] else {
                return Err(Error::new(
                    "inference_failed",
                    "Invalid face presence tensor",
                ));
            };
            landmarks.push(PortraitLandmarks {
                roi: crop.roi,
                coordinates,
                presence_logit,
            });
        }
        portrait_coverage(width, height, &logits, &alphas, &landmarks, face_point)
    }
}
