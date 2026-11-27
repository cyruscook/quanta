use std::env;

use quanta_ml::Worker;

mod support;

const CHART: &[u8] = include_bytes!("../../../tests/fixtures/sam31/orange-ball.png");
const LABELS: &[u8] = include_bytes!("../../../tests/fixtures/sam31/orange-ball-mask.png");
const MANIFEST: &str = include_str!("../../../tests/fixtures/sam31/manifest.json");

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::var_os("QUANTA_SAM31_WORKER").is_some() {
        return Err("release check requires the built-in Meta SAM 3.1 worker".into());
    }
    let worker = Worker::from_env()?.ok_or("set QUANTA_SAM31_CHECKPOINT for release check")?;
    support::check(
        MANIFEST,
        CHART,
        LABELS,
        worker.model(),
        "target/quanta-sam31-failure",
        |rgb, positive, negative, seed| {
            worker.segment(
                rgb.width(),
                rgb.height(),
                rgb.as_raw(),
                positive,
                negative,
                seed,
            )
        },
    )
}
