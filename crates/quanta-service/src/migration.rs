use quanta_core::{Result, Revision};
use quanta_render::{RenderSpec, compare_display_outputs};
use quanta_store::{Manifest, Store};

use crate::{MigrationChannel, MigrationMeasurements, MigrationReport, legacy};

pub(crate) fn report(
    store: &Store,
    manifest: &Manifest,
    base: &str,
    candidate: &Revision,
) -> Result<MigrationReport> {
    let settings = RenderSpec::default();
    let baseline = legacy::render_revision(store, manifest, base, &settings, None)?;
    let current = legacy::render_revision(store, manifest, &candidate.id, &settings, None)?;
    let mut comparison = compare_display_outputs(&baseline, &current, Some(&baseline.frame), 1.0)?;
    let measurements = measure(&comparison.left, &comparison.right);
    // The report includes statistics and digests. The aligned frames are already
    // available by rendering and do not need to be retained in the result.
    comparison.left = Vec::new();
    comparison.right = Vec::new();
    comparison.difference = Vec::new();
    Ok(MigrationReport {
        baseline_revision: base.to_owned(),
        baseline_renderer_version: baseline.settings.renderer_version,
        candidate_renderer_version: current.settings.renderer_version,
        pixel_identical: baseline.pixel_digest == current.pixel_digest,
        baseline_pixel_digest: baseline.pixel_digest,
        candidate_pixel_digest: current.pixel_digest,
        comparison,
        measurements,
    })
}

fn measure(before: &[[f32; 4]], after: &[[f32; 4]]) -> MigrationMeasurements {
    const THRESHOLD: f64 = 1.0;
    let before = output_moments(before, THRESHOLD);
    let after = output_moments(after, THRESHOLD);
    let channels = std::array::from_fn(|channel| {
        let before_mean = before.mean(channel);
        let after_mean = after.mean(channel);
        MigrationChannel {
            channel: ["red", "green", "blue"][channel],
            before_mean,
            after_mean,
            mean_difference: after_mean
                .zip(before_mean)
                .map(|(after, before)| after - before),
            before_clipped_weight: before.clipped[channel],
            after_clipped_weight: after.clipped[channel],
            clipped_weight_difference: after.clipped[channel] - before.clipped[channel],
        }
    });
    MigrationMeasurements {
        units: "normalized-output-channel",
        stage: "output",
        threshold: THRESHOLD,
        before_weight: before.weight,
        after_weight: after.weight,
        channels,
    }
}

#[derive(Default)]
struct Moments {
    weight: f64,
    sum: [f64; 3],
    clipped: [f64; 3],
}

impl Moments {
    fn mean(&self, channel: usize) -> Option<f64> {
        (self.weight > 0.0).then(|| self.sum[channel] / self.weight)
    }
}

fn output_moments(pixels: &[[f32; 4]], threshold: f64) -> Moments {
    let mut moments = Moments::default();
    for pixel in pixels {
        let weight = f64::from(pixel[3]);
        moments.weight += weight;
        for (channel, value) in pixel[..3].iter().copied().enumerate() {
            let value = f64::from(value);
            moments.sum[channel] += value * weight;
            if value >= threshold {
                moments.clipped[channel] += weight;
            }
        }
    }
    moments
}
