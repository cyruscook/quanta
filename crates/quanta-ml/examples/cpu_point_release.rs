use quanta_ml::CpuPoint;

mod support;

const CHART: &[u8] = include_bytes!("../../../tests/fixtures/sam31/orange-ball.png");
const LABELS: &[u8] = include_bytes!("../../../tests/fixtures/sam31/orange-ball-mask.png");
const MANIFEST: &str = include_str!("../../../tests/fixtures/sam31/cpu-point-manifest.json");

fn main() -> Result<(), Box<dyn std::error::Error>> {
    support::check(
        MANIFEST,
        CHART,
        LABELS,
        &CpuPoint::model(),
        "target/quanta-cpu-point-failure",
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
    )
}
