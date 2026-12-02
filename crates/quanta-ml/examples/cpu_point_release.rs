use std::{collections::BTreeSet, fs, path::Path, time::Instant};

use image::{GrayImage, RgbImage};
use quanta_ml::{CpuPoint, CpuPointV2, Model};
use serde::Deserialize;
use serde_json::json;
use support::{CheckResult, Fixture, ModelPin, Prompt};

mod support;

const CHART: &[u8] = include_bytes!("../../../tests/fixtures/sam31/orange-ball.png");
const LABELS: &[u8] = include_bytes!("../../../tests/fixtures/sam31/orange-ball-mask.png");
const MANIFEST: &str = include_str!("../../../tests/fixtures/sam31/cpu-point-manifest.json");
const FAILURE_DIRECTORY: &str = "target/quanta-cpu-point-failure";
const REQUIRED: [&str; 5] = [
    "hair",
    "low-contrast",
    "negative-prompts",
    "similar-colors",
    "small-subject",
];

#[derive(Deserialize)]
struct Dataset {
    schema_version: u32,
    #[serde(flatten)]
    pin: ModelPin,
    protocol: Protocol,
    cases: Vec<PhotoCase>,
}

#[derive(Deserialize)]
struct Protocol {
    minimum_positive_points: usize,
    maximum_positive_points: usize,
    minimum_negative_points: usize,
    maximum_negative_points: usize,
    seed: u64,
}

#[derive(Deserialize)]
struct PhotoCase {
    #[serde(flatten)]
    fixture: Fixture,
    category: String,
    input: String,
    reference: String,
    dimensions: [u32; 2],
    negative_region: Option<NegativeRegion>,
    visible_label: Option<VisibleLabel>,
}

#[derive(Deserialize)]
struct AuditedLabel {
    cases: Vec<LabelCorrection>,
}

#[derive(Deserialize)]
struct LabelCorrection {
    #[serde(flatten)]
    replacement: PhotoCase,
    original_id: String,
    original_reference_sha256: String,
    area_px: LabelAreas,
}

#[derive(Deserialize)]
struct LabelAreas {
    original: usize,
    corrected: usize,
}

#[derive(Deserialize)]
struct VisibleLabel {
    region: [u32; 4],
    minimum_rgb_maximum: u8,
}

#[derive(Deserialize)]
struct NegativeRegion {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    maximum_coverage: f64,
}

fn main() -> CheckResult {
    let original = CpuPoint::model();
    let model = CpuPointV2::model();
    support::check(
        MANIFEST,
        CHART,
        LABELS,
        &original,
        FAILURE_DIRECTORY,
        |rgb, positive, negative, seed| {
            CpuPoint::segment(
                rgb.width(),
                rgb.height(),
                rgb.as_raw(),
                positive,
                negative,
                seed,
            )
        },
    )?;
    let chart: Fixture = serde_json::from_str(MANIFEST)?;
    let (rgb, labels) = support::read_case(&chart, CHART, LABELS, &original)?;
    let prompt = &chart.normalized_request;
    let candidate_chart = CpuPointV2::segment(
        rgb.width(),
        rgb.height(),
        rgb.as_raw(),
        &prompt.positive_points,
        &prompt.negative_points,
        Some(prompt.seed),
    )?;
    support::check_prediction(
        &chart,
        &labels,
        candidate_chart,
        &model,
        FAILURE_DIRECTORY,
        true,
    )?;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let primary = run_dataset(
        &root.join("segmentation-held-out"),
        &original,
        &model,
        &REQUIRED,
    );
    // This first confirmation manifest preserves the priors from its preregistration
    // commit. The final unseen frame below independently pins the shipping priors.
    let initial_candidate = Model {
        weights_sha256: "43019283a15485fe3b26f9536152800dc968d11e72c866b8945fd7de31e553bc"
            .to_owned(),
        ..model.clone()
    };
    let confirmation = run_dataset(
        &root.join("segmentation-confirmation"),
        &initial_candidate,
        &model,
        &["low-contrast", "repeated-texture", "small-subject"],
    );
    let unseen = run_dataset(
        &root.join("segmentation-final"),
        &model,
        &model,
        &["small-subject"],
    );
    let failures = [primary, confirmation, unseen]
        .into_iter()
        .filter_map(Result::err)
        .map(|error| error.to_string())
        .collect::<Vec<_>>();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n").into())
    }
}

fn run_dataset(root: &Path, registered: &Model, model: &Model, required: &[&str]) -> CheckResult {
    let dataset: Dataset = serde_json::from_slice(&fs::read(root.join("manifest.json"))?)?;
    support::check_pin(&dataset.pin, registered)?;
    let categories: BTreeSet<_> = dataset
        .cases
        .iter()
        .map(|case| case.category.as_str())
        .collect();
    let ids: BTreeSet<_> = dataset.cases.iter().map(|case| &case.fixture.id).collect();
    if dataset.schema_version != 1
        || categories != required.iter().copied().collect()
        || ids.len() != dataset.cases.len()
    {
        return Err(
            "held-out segmentation corpus must contain unique fixtures in all required categories"
                .into(),
        );
    }
    let failures = dataset
        .cases
        .iter()
        .filter_map(|case| {
            run_case(root, case, &dataset.protocol, registered, model)
                .err()
                .map(|error| format!("{}: {error}", case.fixture.id))
        })
        .collect::<Vec<_>>();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n").into())
    }
}

fn run_case(
    root: &Path,
    case: &PhotoCase,
    protocol: &Protocol,
    registered: &Model,
    model: &Model,
) -> CheckResult {
    let input = fs::read(root.join(&case.input))?;
    let reference = fs::read(root.join(&case.reference))?;
    let (rgb, reference) = support::read_case(&case.fixture, &input, &reference, registered)?;
    if [rgb.width(), rgb.height()] != case.dimensions {
        return Err("unexpected working frame dimensions".into());
    }
    let prompt = &case.fixture.normalized_request;
    verify_protocol(prompt, protocol, &reference)?;
    if let Some(rule) = &case.visible_label {
        verify_visible_label(&rgb, &reference, rule)?;
    }
    let started = Instant::now();
    let prediction = CpuPointV2::segment(
        rgb.width(),
        rgb.height(),
        rgb.as_raw(),
        &prompt.positive_points,
        &prompt.negative_points,
        Some(prompt.seed),
    )?;
    if let Some(directory) = std::env::var_os("QUANTA_SEGMENT_COMPARISON_DIR") {
        let corrected_ms = started.elapsed().as_secs_f64() * 1000.0;
        let started = Instant::now();
        let first = CpuPointV2::segment(
            rgb.width(),
            rgb.height(),
            rgb.as_raw(),
            &prompt.positive_points[..1],
            &[],
            Some(prompt.seed),
        )?;
        let first_ms = started.elapsed().as_secs_f64() * 1000.0;
        let directory = Path::new(&directory);
        fs::create_dir_all(directory)?;
        let fixture = &case.fixture.id;
        fs::write(
            directory.join(format!("{fixture}-first.u8")),
            &first.coverage,
        )?;
        fs::write(
            directory.join(format!("{fixture}-corrected.u8")),
            &prediction.coverage,
        )?;
        println!(
            "{}",
            json!({"interaction_fixture": fixture, "first_ms": first_ms, "corrected_ms": corrected_ms}),
        );
    }
    let fitted = prediction.settings["fitted_components_sha256"]
        .as_str()
        .unwrap_or_default();
    if fitted.len() != 64
        || !fitted.bytes().all(|byte| byte.is_ascii_hexdigit())
        || prediction.settings["seed"] != prompt.seed
        || prediction.preprocessing["input"]["width"] != rgb.width()
        || prediction.preprocessing["input"]["height"] != rgb.height()
        || prediction.preprocessing["output_mapping"]["frame"] != "input raster"
    {
        return Err("CPU inference omitted required fitted-model or frame provenance".into());
    }
    let negative_check = match &case.negative_region {
        Some(region) => {
            verify_negatives(&case.fixture.id, region, &prediction.coverage, &reference)
        }
        None if case.category == "negative-prompts" => {
            Err("negative-prompt case must pin a distractor region".into())
        }
        None => Ok(()),
    };
    if case.fixture.id == "earthrise" {
        // Preserve the registered oracle and outcome in the report. A separate
        // image-coordinate audit describes the original trace's vertical offset.
        support::check_prediction(
            &case.fixture,
            &reference,
            prediction.clone(),
            model,
            FAILURE_DIRECTORY,
            false,
        )?;
        let audit: AuditedLabel =
            serde_json::from_slice(&fs::read(root.join("earthrise-visible-v2.json"))?)?;
        let [correction] = audit.cases.as_slice() else {
            return Err("Earthrise audit must name one replacement".into());
        };
        let corrected = &correction.replacement;
        if correction.original_id != case.fixture.id
            || correction.original_reference_sha256 != case.fixture.reference_sha256
            || corrected.fixture.input_sha256 != case.fixture.input_sha256
            || corrected.fixture.normalized_request != case.fixture.normalized_request
            || corrected.fixture.minimum_iou != case.fixture.minimum_iou
            || corrected.dimensions != case.dimensions
            || reference.as_raw().iter().filter(|&&x| x != 0).count() != correction.area_px.original
        {
            return Err(
                "Earthrise audit differs from the registered input, prompt or threshold".into(),
            );
        }
        let labels = fs::read(root.join(&corrected.reference))?;
        let (_, labels) = support::read_case(&corrected.fixture, &input, &labels, registered)?;
        let rule = corrected
            .visible_label
            .as_ref()
            .ok_or("Earthrise audit requires its independent color rule")?;
        verify_visible_label(&rgb, &labels, rule)?;
        if labels.as_raw().iter().filter(|&&x| x != 0).count() != correction.area_px.corrected {
            return Err("Earthrise corrected label area differs from its audit".into());
        }
        support::check_prediction(
            &corrected.fixture,
            &labels,
            prediction,
            model,
            FAILURE_DIRECTORY,
            true,
        )?;
    } else {
        support::check_prediction(
            &case.fixture,
            &reference,
            prediction,
            model,
            FAILURE_DIRECTORY,
            true,
        )?;
    }
    negative_check
}

fn verify_visible_label(
    image: &RgbImage,
    reference: &GrayImage,
    rule: &VisibleLabel,
) -> CheckResult {
    let [x0, y0, x1, y1] = rule.region;
    if x0 >= x1 || y0 >= y1 || x1 > image.width() || y1 > image.height() {
        return Err("visible subject audit names a rectangle outside the frame".into());
    }
    for (x, y, pixel) in image.enumerate_pixels() {
        let visible = (x0..x1).contains(&x)
            && (y0..y1).contains(&y)
            && pixel.0.into_iter().max().unwrap_or(0) > rule.minimum_rgb_maximum;
        if reference.get_pixel(x, y).0[0] != if visible { 255 } else { 0 } {
            return Err(format!(
                "visible subject label disagrees with the registered image rule at ({x}, {y})"
            )
            .into());
        }
    }
    Ok(())
}

fn verify_protocol(prompt: &Prompt, protocol: &Protocol, reference: &GrayImage) -> CheckResult {
    if !(protocol.minimum_positive_points..=protocol.maximum_positive_points)
        .contains(&prompt.positive_points.len())
        || !(protocol.minimum_negative_points..=protocol.maximum_negative_points)
            .contains(&prompt.negative_points.len())
        || prompt.seed != protocol.seed
    {
        return Err("fixture prompt violates the registered budget or seed".into());
    }
    for (points, target) in [(&prompt.positive_points, 255), (&prompt.negative_points, 0)] {
        let mut unique = BTreeSet::new();
        for &[x, y] in points {
            if !(0.0..f64::from(reference.width())).contains(&x)
                || !(0.0..f64::from(reference.height())).contains(&y)
                || x.fract() != 0.5
                || y.fract() != 0.5
                || !unique.insert((x as u32, y as u32))
                || reference.get_pixel(x as u32, y as u32).0[0] != target
            {
                return Err(
                    "fixture prompt must name a unique pixel center in its labeled class".into(),
                );
            }
        }
    }
    Ok(())
}

fn verify_negatives(
    id: &str,
    region: &NegativeRegion,
    coverage: &[u8],
    label: &GrayImage,
) -> CheckResult {
    let width = label.width();
    let Some(x_end) = region.x.checked_add(region.width) else {
        return Err("negative region dimensions overflow".into());
    };
    let Some(y_end) = region.y.checked_add(region.height) else {
        return Err("negative region dimensions overflow".into());
    };
    if region.width == 0
        || region.height == 0
        || x_end > width
        || y_end > label.height()
        || !(0.0..1.0).contains(&region.maximum_coverage)
        || coverage.len() != label.as_raw().len()
    {
        return Err("invalid negative region or raster size".into());
    }
    let mut covered = 0;
    for y in region.y..y_end {
        for x in region.x..x_end {
            if label.get_pixel(x, y).0[0] != 0 {
                return Err("negative region contains labeled foreground".into());
            }
            covered += usize::from(
                coverage[(u64::from(y) * u64::from(width) + u64::from(x)) as usize] == 255,
            );
        }
    }
    let fraction = covered as f64 / (f64::from(region.width) * f64::from(region.height));
    let passed = fraction <= region.maximum_coverage;
    println!(
        "{}",
        json!({
            "fixture": id,
            "check": "negative_region",
            "foreground_fraction": fraction,
            "maximum_coverage": region.maximum_coverage,
            "passed": passed
        })
    );
    if passed {
        Ok(())
    } else {
        Err(format!(
            "negative distractor coverage {fraction:.3} exceeds {:.3}",
            region.maximum_coverage
        )
        .into())
    }
}
