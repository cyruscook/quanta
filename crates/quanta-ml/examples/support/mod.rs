use std::{env, fs, path::PathBuf};

use image::{GrayImage, ImageFormat};
use quanta_ml::{Inference, Model};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
struct Fixture {
    id: String,
    input_sha256: String,
    reference_sha256: String,
    model_revision: String,
    weights_sha256: String,
    normalized_request: Prompt,
    minimum_iou: f64,
}

#[derive(Deserialize)]
struct Prompt {
    model: String,
    positive_points: Vec<[f64; 2]>,
    negative_points: Vec<[f64; 2]>,
    seed: u64,
}

pub fn check(
    manifest: &str,
    input: &[u8],
    labels: &[u8],
    model: &Model,
    default_failure_directory: &str,
    segment: impl FnOnce(
        &image::RgbImage,
        &[[f64; 2]],
        &[[f64; 2]],
        Option<u64>,
    ) -> quanta_core::Result<Inference>,
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture: Fixture = serde_json::from_str(manifest)?;
    if fixture.input_sha256 != hex::encode(Sha256::digest(input))
        || fixture.reference_sha256 != hex::encode(Sha256::digest(labels))
    {
        return Err("segmentation release fixture checksum mismatch".into());
    }
    let prompt = fixture.normalized_request;
    if fixture.model_revision != model.model_revision
        || fixture.weights_sha256 != model.weights_sha256
        || prompt.model != model.id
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

    let inference = segment(
        &rgb,
        &prompt.positive_points,
        &prompt.negative_points,
        Some(prompt.seed),
    )?;
    if &inference.model != model || inference.coverage.len() != reference.as_raw().len() {
        return Err("segmentation execution returned a different model or raster grid".into());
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
            "coverage_sha256": hex::encode(Sha256::digest(&inference.coverage)),
            "intersection": intersection,
            "union": union,
            "iou": iou,
            "minimum_iou": fixture.minimum_iou,
            "passed": iou >= fixture.minimum_iou
        })
    );
    if iou < fixture.minimum_iou {
        let directory = env::var_os("QUANTA_SEGMENT_FAILURE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(default_failure_directory));
        fs::create_dir_all(&directory)?;
        let differences: Vec<u8> = inference
            .coverage
            .iter()
            .zip(reference.as_raw())
            .map(|(&actual, &expected)| actual.abs_diff(expected))
            .collect();
        let first_difference = differences.iter().position(|&byte| byte != 0).unwrap();
        let (width, height) = rgb.dimensions();
        let actual = GrayImage::from_raw(width, height, inference.coverage).unwrap();
        let difference = GrayImage::from_raw(width, height, differences).unwrap();
        actual.save(directory.join("actual-mask.png"))?;
        reference.save(directory.join("reference-mask.png"))?;
        difference.save(directory.join("difference.png"))?;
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
