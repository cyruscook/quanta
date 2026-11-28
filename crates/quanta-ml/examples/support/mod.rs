use std::{env, fs, path::PathBuf};

use image::{GrayImage, ImageFormat, RgbImage};
use quanta_ml::{Inference, Model};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

pub type CheckResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
pub struct ModelPin {
    pub model_revision: String,
    pub weights_sha256: String,
}

#[derive(Deserialize)]
struct Standalone {
    #[serde(flatten)]
    fixture: Fixture,
    #[serde(flatten)]
    pin: ModelPin,
}

#[derive(Deserialize)]
pub struct Fixture {
    pub id: String,
    pub input_sha256: String,
    pub reference_sha256: String,
    pub normalized_request: Prompt,
    pub minimum_iou: f64,
}

#[derive(Deserialize, PartialEq)]
pub struct Prompt {
    pub model: String,
    pub positive_points: Vec<[f64; 2]>,
    pub negative_points: Vec<[f64; 2]>,
    pub seed: u64,
}

pub fn check(
    manifest: &str,
    input: &[u8],
    labels: &[u8],
    model: &Model,
    default_failure_directory: &str,
    segment: impl FnOnce(
        &RgbImage,
        &[[f64; 2]],
        &[[f64; 2]],
        Option<u64>,
    ) -> quanta_core::Result<Inference>,
) -> CheckResult {
    let manifest: Standalone = serde_json::from_str(manifest)?;
    check_pin(&manifest.pin, model)?;
    let case = &manifest.fixture;
    let (rgb, reference) = read_case(case, input, labels, model)?;
    let prompt = &case.normalized_request;
    let inference = segment(
        &rgb,
        &prompt.positive_points,
        &prompt.negative_points,
        Some(prompt.seed),
    )?;
    check_prediction(
        case,
        &reference,
        inference,
        model,
        default_failure_directory,
        true,
    )
}

pub fn check_pin(pin: &ModelPin, model: &Model) -> CheckResult {
    if pin.model_revision != model.model_revision || pin.weights_sha256 != model.weights_sha256 {
        return Err("invalid release fixture model revision or weights digest".into());
    }
    Ok(())
}

pub fn read_case(
    fixture: &Fixture,
    input: &[u8],
    labels: &[u8],
    model: &Model,
) -> CheckResult<(RgbImage, GrayImage)> {
    if fixture.input_sha256 != hex::encode(Sha256::digest(input))
        || fixture.reference_sha256 != hex::encode(Sha256::digest(labels))
    {
        return Err("segmentation release fixture checksum mismatch".into());
    }
    if fixture.normalized_request.model != model.id
        || !(0.0 < fixture.minimum_iou && fixture.minimum_iou <= 1.0)
    {
        return Err("invalid release fixture model or IoU threshold".into());
    }
    let rgb = image::load_from_memory_with_format(input, ImageFormat::Png)?.into_rgb8();
    let reference = image::load_from_memory_with_format(labels, ImageFormat::Png)?.into_luma8();
    if reference.dimensions() != rgb.dimensions()
        || reference
            .as_raw()
            .iter()
            .any(|byte| !matches!(byte, 0 | 255))
        || !reference.as_raw().contains(&255)
    {
        return Err("invalid binary labels in the segmentation release fixture".into());
    }

    Ok((rgb, reference))
}

pub fn check_prediction(
    fixture: &Fixture,
    reference: &GrayImage,
    inference: Inference,
    model: &Model,
    default_failure_directory: &str,
    required: bool,
) -> CheckResult {
    if &inference.model != model
        || inference.coverage.len() != reference.as_raw().len()
        || inference
            .coverage
            .iter()
            .any(|byte| !matches!(byte, 0 | 255))
    {
        return Err(
            "segmentation execution returned a different model or invalid binary coverage".into(),
        );
    }
    let mut intersection = 0;
    let mut union = 0;
    for (&actual, &expected) in inference.coverage.iter().zip(reference.as_raw()) {
        intersection += usize::from(actual == 255 && expected == 255);
        union += usize::from(actual == 255 || expected == 255);
    }
    let iou = intersection as f64 / union as f64;
    println!(
        "{}",
        json!({
            "fixture": fixture.id,
            "model": inference.model,
            "settings": inference.settings,
            "preprocessing": inference.preprocessing,
            "input_sha256": fixture.input_sha256,
            "reference_sha256": fixture.reference_sha256,
            "coverage_sha256": hex::encode(Sha256::digest(&inference.coverage)),
            "intersection": intersection,
            "union": union,
            "iou": iou,
            "minimum_iou": fixture.minimum_iou,
            "required": required,
            "passed": iou >= fixture.minimum_iou
        })
    );
    if iou < fixture.minimum_iou {
        let directory = env::var_os("QUANTA_SEGMENT_FAILURE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(default_failure_directory))
            .join(&fixture.id);
        fs::create_dir_all(&directory)?;
        let differences: Vec<u8> = inference
            .coverage
            .iter()
            .zip(reference.as_raw())
            .map(|(&actual, &expected)| actual.abs_diff(expected))
            .collect();
        let first_difference = differences.iter().position(|&byte| byte != 0).unwrap();
        let (width, height) = reference.dimensions();
        let actual = GrayImage::from_raw(width, height, inference.coverage).unwrap();
        let difference = GrayImage::from_raw(width, height, differences).unwrap();
        actual.save(directory.join("actual-mask.png"))?;
        reference.save(directory.join("reference-mask.png"))?;
        difference.save(directory.join("difference.png"))?;
        if !required {
            return Ok(());
        }
        return Err(format!(
            "mask IoU {iou:.3} is below {:.3}. First mismatched pixel at ({}, {}). See {}",
            fixture.minimum_iou,
            first_difference % width as usize,
            first_difference / width as usize,
            directory.display()
        )
        .into());
    }
    Ok(())
}
