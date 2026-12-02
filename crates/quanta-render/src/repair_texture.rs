const EDGE: usize = 256;
const PLANE: usize = EDGE * EDGE;
const MIN_PERIOD: usize = 6;
const MAX_PERIOD: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureAxis {
    Rows,
    Columns,
}

#[derive(Clone, Copy, Debug)]
pub struct TexturePeriod {
    pub axis: TextureAxis,
    pub pixels: usize,
    pub correlation: f64,
    pub prominence: f64,
}

/// Estimate a consistent local period using known pixels in the MI-GAN input window.
/// The tensor is NCHW `[known-0.5, (2*sRGB-1)*known]` with 256-pixel sides.
pub fn repair_texture_period(input: &[f32]) -> Option<TexturePeriod> {
    if input.len() != 4 * PLANE {
        return None;
    }
    let luma: Vec<_> = (0..PLANE)
        .map(|i| {
            (0.2126 * f64::from(input[PLANE + i])
                + 0.7152 * f64::from(input[2 * PLANE + i])
                + 0.0722 * f64::from(input[3 * PLANE + i]))
                * 0.5
        })
        .collect();
    let mut best = None;
    for axis in [TextureAxis::Rows, TextureAxis::Columns] {
        let index = |x, y| match axis {
            TextureAxis::Rows => x * EDGE + y,
            TextureAxis::Columns => y * EDGE + x,
        };
        let mut details = vec![None; EDGE * (EDGE - 2)];
        for y in 0..EDGE {
            for x in 0..EDGE - 2 {
                let first = index(x, y);
                let last = index(x + 2, y);
                if input[first] > 0.0 && input[last] > 0.0 {
                    details[y * (EDGE - 2) + x] = Some((luma[last] - luma[first]) * 0.5);
                }
            }
        }
        let scores: Vec<_> = (MIN_PERIOD - 2..=MAX_PERIOD + 2)
            .map(|lag| correlations(&details, lag))
            .collect();
        for lag in MIN_PERIOD..=MAX_PERIOD {
            let i = lag - (MIN_PERIOD - 2);
            let correlation = lower_quartile(scores[i]);
            let prominence = lower_quartile(std::array::from_fn(|q| {
                scores[i][q] - 0.5 * (scores[i - 2][q] + scores[i + 2][q])
            }));
            let score = correlation.min(5.0 * prominence);
            if correlation >= 0.65
                && prominence >= 0.12
                && best.is_none_or(|(previous, _)| score > previous)
            {
                best = Some((
                    score,
                    TexturePeriod {
                        axis,
                        pixels: lag,
                        correlation,
                        prominence,
                    },
                ));
            }
        }
    }
    best.map(|(_, period)| period)
}

fn lower_quartile(mut values: [f64; 4]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[1]
}

fn correlations(details: &[Option<f64>], lag: usize) -> [f64; 4] {
    std::array::from_fn(|quadrant| {
        let x_start = (quadrant % 2) * 128;
        let y_start = (quadrant / 2) * 128;
        let mut moments = Moments::default();
        for y in y_start..y_start + 128 {
            for x in x_start..x_start + 126 - lag {
                let first = y * (EDGE - 2) + x;
                if let (Some(left), Some(right)) = (details[first], details[first + lag]) {
                    moments.push(left, right);
                }
            }
        }
        moments.correlation()
    })
}

#[derive(Default)]
struct Moments {
    count: u32,
    x: f64,
    y: f64,
    xx: f64,
    yy: f64,
    xy: f64,
}

impl Moments {
    fn push(&mut self, x: f64, y: f64) {
        self.count += 1;
        self.x += x;
        self.y += y;
        self.xx += x * x;
        self.yy += y * y;
        self.xy += x * y;
    }

    fn correlation(&self) -> f64 {
        if self.count < 200 {
            return -1.0;
        }
        let n = f64::from(self.count);
        let vx = (self.xx / n - (self.x / n).powi(2)).max(0.0);
        let vy = (self.yy / n - (self.y / n).powi(2)).max(0.0);
        let scale = libm::sqrt(vx * vy);
        if scale <= 0.003_f64.powi(2) {
            -1.0
        } else {
            (self.xy / n - self.x * self.y / (n * n)) / scale
        }
    }
}
