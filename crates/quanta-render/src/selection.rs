use std::collections::VecDeque;

use quanta_core::{ColorTolerance, Error, Mask, MaskKind, QResult};

use crate::{
    adjust::linear_srgb_to_oklab,
    geometry::{Mapping, contains},
    pixels::{PixelBounds, allocation_error, sample_bilinear},
};

pub const SELECTION_SCRATCH_BYTES_PER_PIXEL: u64 = 5;

pub fn selection_scratch_bytes_per_pixel(kind: &MaskKind) -> u64 {
    match kind {
        MaskKind::Refine { .. } => SELECTION_SCRATCH_BYTES_PER_PIXEL,
        MaskKind::Adjust { feather: 1.., .. } => 4,
        _ => 0,
    }
}

const FOREGROUND: u8 = 1;
const BACKGROUND: u8 = 2;

pub(crate) fn validate_version(version: u32) -> QResult<()> {
    if version == 1 {
        Ok(())
    } else {
        Err(parameter(
            "version",
            "This mask algorithm requires version 1",
        ))
    }
}

pub(crate) fn validate_samples(
    include: &[[f64; 2]],
    exclude: &[[f64; 2]],
    tolerance: ColorTolerance,
) -> QResult<()> {
    if !(1..=32).contains(&include.len()) {
        return Err(parameter("include", "Provide one to 32 positive samples"));
    }
    if exclude.len() > 32 {
        return Err(parameter("exclude", "Provide up to 32 negative samples"));
    }
    for (field, value, min, max) in [
        ("tolerance.hue", tolerance.hue, 0.1, 180.0),
        ("tolerance.chroma", tolerance.chroma, 0.001, 1.0),
        ("tolerance.lightness", tolerance.lightness, 0.001, 1.0),
        ("tolerance.feather", tolerance.feather, 0.0, 2.0),
    ] {
        if !(min..=max).contains(&value) {
            return Err(
                parameter(field, "Color tolerance is outside the permitted range")
                    .detail("minimum", min)
                    .detail("maximum", max),
            );
        }
    }
    Ok(())
}

pub(crate) fn validate_refinement(offset: i32, edge_radius: u32) -> QResult<()> {
    if !(-32..=32).contains(&offset) {
        return Err(parameter(
            "offset",
            "Offset must be in [-32, 32] source pixels",
        ));
    }
    if edge_radius > 8 || (edge_radius == 0 && offset == 0) {
        return Err(parameter(
            "edge_radius",
            "Set an edge radius up to eight pixels or a nonzero offset",
        ));
    }
    Ok(())
}

pub(crate) fn parameter(field: &str, message: &str) -> Error {
    Error::new("invalid_parameter", message).field(field)
}

fn coverage_plane(count: usize) -> QResult<Vec<f32>> {
    let mut coverage = Vec::new();
    coverage
        .try_reserve_exact(count)
        .map_err(|_| allocation_error())?;
    coverage.resize(count, 0.0);
    Ok(coverage)
}

#[derive(Clone, Copy)]
struct Color {
    lightness: f64,
    chroma: f64,
    hue: f64,
}

impl Color {
    fn from_pixel(pixel: [f32; 4]) -> Self {
        let [lightness, a, b] = linear_srgb_to_oklab(rgb(pixel));
        Self {
            lightness,
            chroma: libm::hypot(a, b),
            hue: libm::atan2(b, a).to_degrees(),
        }
    }

    fn coverage(self, sample: Self, tolerance: ColorTolerance) -> f32 {
        let angle = (self.hue - sample.hue).abs();
        // Hue loses meaning around the neutral axis in proportion to the lesser chroma.
        let hue_weight = (self.chroma.min(sample.chroma) / 0.025).min(1.0);
        let distance = (angle.min(360.0 - angle) * hue_weight / tolerance.hue)
            .max((self.chroma - sample.chroma).abs() / tolerance.chroma)
            .max((self.lightness - sample.lightness).abs() / tolerance.lightness);
        if distance <= 1.0 {
            1.0
        } else if tolerance.feather == 0.0 {
            0.0
        } else {
            let t = ((distance - 1.0) / tolerance.feather).clamp(0.0, 1.0);
            (1.0 - t * t * (3.0 - 2.0 * t)) as f32
        }
    }
}

fn rgb([r, g, b, _]: [f32; 4]) -> [f64; 3] {
    [f64::from(r), f64::from(g), f64::from(b)]
}

pub(crate) fn sampled_color(
    mask: &Mask,
    pixels: &[[f32; 4]],
    width: u32,
    height: u32,
) -> QResult<Vec<f32>> {
    let MaskKind::SampledColor {
        include,
        exclude,
        tolerance,
        ..
    } = &mask.kind
    else {
        unreachable!("sampled color masks are validated before evaluation");
    };
    let mapping = Mapping::mask(mask)?;
    let bounds = PixelBounds {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let samples = |field: &str, points: &[[f64; 2]]| {
        points
            .iter()
            .enumerate()
            .map(|(index, &point)| {
                let source = mapping
                    .to_source(point)
                    .filter(|&p| contains(width, height, p))
                    .ok_or_else(|| {
                        parameter(field, "Sample lies outside the source image")
                            .detail("sample_index", index)
                    })?;
                let pixel = sample_bilinear(pixels, width, bounds, source);
                if pixel[3] <= 0.0 {
                    return Err(parameter(field, "Sample has no visible color")
                        .detail("sample_index", index));
                }
                Ok(Color::from_pixel(pixel))
            })
            .collect::<QResult<Vec<_>>>()
    };
    let includes = samples("include", include)?;
    let excludes = samples("exclude", exclude)?;
    let mut result = coverage_plane(pixels.len())?;
    for (weight, &pixel) in result.iter_mut().zip(pixels) {
        if pixel[3] <= 0.0 {
            continue;
        }
        let color = Color::from_pixel(pixel);
        let union = |samples: &[Color]| {
            samples
                .iter()
                .map(|&sample| color.coverage(sample, *tolerance))
                .fold(0.0, f32::max)
        };
        let positive = union(&includes);
        if positive > 0.0 {
            *weight = positive * (1.0 - union(&excludes));
        }
    }
    Ok(result)
}

pub(crate) fn feather(mut coverage: Vec<f32>, width: usize, radius: u32) -> QResult<Vec<f32>> {
    let height = coverage.len() / width;
    let mut horizontal = coverage_plane(coverage.len())?;
    // Three nearly equal box radii approximate a Gaussian, with total support
    // exactly the requested radius. Extend the boundary to avoid dark borders.
    for pass in 0..3 {
        let r = ((radius + pass) / 3) as usize;
        if r == 0 {
            continue;
        }
        for (row, output) in coverage
            .chunks_exact(width)
            .zip(horizontal.chunks_exact_mut(width))
        {
            box_filter(width, r, |x| row[x], |x, v| output[x] = v);
        }
        for x in 0..width {
            box_filter(
                height,
                r,
                |y| horizontal[y * width + x],
                |y, v| coverage[y * width + x] = v,
            );
        }
    }
    Ok(coverage)
}

fn box_filter(
    length: usize,
    radius: usize,
    input: impl Fn(usize) -> f32,
    mut output: impl FnMut(usize, f32),
) {
    let last = length - 1;
    let scale = 1.0 / (2 * radius + 1) as f64;
    let mut sum = f64::from(input(0)) * (radius + 1) as f64
        + f64::from(input(last)) * radius.saturating_sub(last) as f64;
    // Repair uses exact zero to identify donors. Reset rounding residue
    // as soon as the last positive sample leaves the window.
    let mut support_end = radius;
    for i in 1..=radius.min(last) {
        let value = input(i);
        sum += f64::from(value);
        if value > 0.0 {
            support_end = i + radius;
        }
    }
    output(0, (sum * scale) as f32);
    for i in 1..length {
        let entering = input((i + radius).min(last));
        sum += f64::from(entering) - f64::from(input(i.saturating_sub(radius + 1)));
        if entering > 0.0 {
            support_end = i + 2 * radius;
        } else if i > support_end {
            sum = 0.0;
        }
        output(i, (sum * scale).clamp(0.0, 1.0) as f32);
    }
}

pub(crate) fn refine(
    mut coverage: Vec<f32>,
    width: usize,
    height: usize,
    offset: i32,
    edge_radius: u32,
    guide: Option<&[[f32; 4]]>,
) -> QResult<Vec<f32>> {
    if offset != 0 {
        let mut horizontal = coverage_plane(coverage.len())?;
        let radius = offset.unsigned_abs() as usize;
        let grow = offset > 0;
        let mut extrema = VecDeque::with_capacity(2 * radius + 1);
        for (row, output) in coverage
            .chunks_exact(width)
            .zip(horizontal.chunks_exact_mut(width))
        {
            filter_extrema(
                &mut extrema,
                width,
                radius,
                grow,
                |i| row[i],
                |i, v| output[i] = v,
            );
        }
        for x in 0..width {
            filter_extrema(
                &mut extrema,
                height,
                radius,
                grow,
                |y| horizontal[y * width + x],
                |y, v| coverage[y * width + x] = v,
            );
        }
    }
    if let Some(guide) = guide {
        let mut output = coverage_plane(coverage.len())?;
        // A mixed neighborhood needs both endpoint classes. Screen for these in two linear
        // passes so the color search only visits a band around the coarse mask boundary.
        let mut horizontal = Vec::new();
        horizontal
            .try_reserve_exact(coverage.len())
            .map_err(|_| allocation_error())?;
        horizontal.resize(coverage.len(), 0);
        let radius = edge_radius as usize;
        for (row, flags) in coverage
            .chunks_exact(width)
            .zip(horizontal.chunks_exact_mut(width))
        {
            filter_presence(width, radius, |x| class(row[x]), |x, mask| flags[x] = mask);
        }
        for x in 0..width {
            filter_presence(
                height,
                radius,
                |y| horizontal[y * width + x],
                |y, classes| {
                    let i = y * width + x;
                    output[i] = if classes == FOREGROUND | BACKGROUND {
                        trace_edge(&coverage, guide, i, width, height, edge_radius)
                    } else {
                        coverage[i]
                    };
                },
            );
        }
        Ok(output)
    } else {
        Ok(coverage)
    }
}

pub(crate) fn input_coverage(
    width: u32,
    height: u32,
    mut sample: impl FnMut([f64; 2]) -> f32,
) -> QResult<Vec<f32>> {
    let mut coverage = coverage_plane(width as usize * height as usize)?;
    for (index, weight) in coverage.iter_mut().enumerate() {
        *weight = sample(crate::pixel_center(index, width));
    }
    Ok(coverage)
}

fn filter_extrema(
    queue: &mut VecDeque<(usize, f32)>,
    length: usize,
    radius: usize,
    grow: bool,
    input: impl Fn(usize) -> f32,
    mut output: impl FnMut(usize, f32),
) {
    queue.clear();
    let mut next = 0;
    for i in 0..length {
        while queue
            .front()
            .is_some_and(|&(j, _)| j < i.saturating_sub(radius))
        {
            queue.pop_front();
        }
        while next < (i + radius + 1).min(length) {
            let v = input(next);
            while queue
                .back()
                .is_some_and(|&(_, prior)| if grow { prior <= v } else { prior >= v })
            {
                queue.pop_back();
            }
            queue.push_back((next, v));
            next += 1;
        }
        output(i, queue.front().expect("center is in the window").1);
    }
}

fn class(weight: f32) -> u8 {
    if weight >= 0.95 {
        FOREGROUND
    } else if weight <= 0.05 {
        BACKGROUND
    } else {
        0
    }
}

fn filter_presence(
    length: usize,
    radius: usize,
    input: impl Fn(usize) -> u8,
    mut output: impl FnMut(usize, u8),
) {
    let mut counts = [0; 2];
    let mut update = |flags: u8, delta: i32| {
        for (i, flag) in [FOREGROUND, BACKGROUND].into_iter().enumerate() {
            if flags & flag != 0 {
                counts[i] += delta;
            }
        }
        u8::from(counts[0] > 0) * FOREGROUND | u8::from(counts[1] > 0) * BACKGROUND
    };
    let mut end = radius.min(length);
    let mut flags = 0;
    for i in 0..end {
        flags = update(input(i), 1);
    }
    for i in 0..length {
        if let Some(prior) = i.checked_sub(radius + 1) {
            flags = update(input(prior), -1);
        }
        if end < length {
            flags = update(input(end), 1);
            end += 1;
        }
        output(i, flags);
    }
}

fn trace_edge(
    coverage: &[f32],
    guide: &[[f32; 4]],
    index: usize,
    width: usize,
    height: usize,
    radius: u32,
) -> f32 {
    let prior = coverage[index];
    if guide[index][3] <= 0.0 {
        return prior;
    }
    let center = rgb(guide[index]);
    let (x, y) = (index % width, index / width);
    let mut foreground = Anchor::default();
    let mut background = Anchor::default();
    let mut observe = |i: usize, distance: u32| {
        let class = class(coverage[i]);
        let endpoint = match class {
            FOREGROUND => &mut foreground,
            BACKGROUND => &mut background,
            _ => return,
        };
        if guide[i][3] <= 0.0 {
            return;
        }
        let color = rgb(guide[i]);
        let scale = center
            .into_iter()
            .chain(color)
            .map(f64::abs)
            .fold(0.02, f64::max);
        let delta = difference(center, color);
        let cost = f64::from(distance)
            + squared_length(delta) / (scale * scale) * f64::from(radius * radius);
        endpoint.observe(cost, color, stable_at(coverage, width, height, i, class));
    };
    for (dx, dy) in [
        (-1, -1),
        (0, -1),
        (1, -1),
        (-1, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ] {
        for r in 1..=radius {
            let (nx, ny) = (x as i64 + dx * i64::from(r), y as i64 + dy * i64::from(r));
            if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                break;
            }
            observe(
                ny as usize * width + nx as usize,
                r * r * (dx * dx + dy * dy) as u32,
            );
        }
    }
    let (Some(fg), Some(bg)) = (foreground.color(), background.color()) else {
        return prior;
    };
    // A pixel along a local foreground/background color segment can represent a mixed edge.
    let axis = difference(fg, bg);
    let contrast = squared_length(axis);
    let scale = fg.into_iter().chain(bg).map(f64::abs).fold(0.02, f64::max);
    if contrast <= (0.035 * scale).powi(2) {
        return prior;
    }
    let displacement = difference(center, bg);
    let alpha = (axis
        .into_iter()
        .zip(displacement)
        .map(|(a, b)| a * b)
        .sum::<f64>()
        / contrast)
        .clamp(0.0, 1.0);
    let residual = difference(displacement, axis.map(|n| n * alpha));
    if squared_length(residual) > contrast * 0.16 {
        return prior;
    }
    alpha as f32
}

#[derive(Default)]
struct Anchor {
    stable: Option<(f64, [f64; 3])>,
    any: Option<(f64, [f64; 3])>,
}

impl Anchor {
    fn observe(&mut self, cost: f64, color: [f64; 3], stable: bool) {
        if stable && self.stable.is_none_or(|(best, _)| cost < best) {
            self.stable = Some((cost, color));
        }
        if self.any.is_none_or(|(best, _)| cost < best) {
            self.any = Some((cost, color));
        }
    }

    fn color(&self) -> Option<[f64; 3]> {
        self.stable.or(self.any).map(|(_, color)| color)
    }
}

fn stable_at(coverage: &[f32], width: usize, height: usize, i: usize, expected: u8) -> bool {
    let (x, y) = (i % width, i / width);
    (x == 0 || class(coverage[i - 1]) == expected)
        && (x + 1 == width || class(coverage[i + 1]) == expected)
        && (y == 0 || class(coverage[i - width]) == expected)
        && (y + 1 == height || class(coverage[i + width]) == expected)
}

fn difference(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn squared_length(vector: [f64; 3]) -> f64 {
    vector.into_iter().map(|n| n * n).sum()
}

#[cfg(test)]
mod tests {
    use super::feather;

    #[test]
    fn feather_has_exact_support_and_preserves_interior_energy() {
        let mut plane = vec![0.0; 11 * 9];
        plane[4 * 11 + 5] = 1.0;
        let result = feather(plane, 11, 3).unwrap();
        // Three radius-one passes convolve [1,1,1]/3 with itself twice.
        let kernel = [0., 1., 3., 6., 7., 6., 3., 1., 0.];
        for (index, actual) in result.iter().enumerate() {
            let x = index % 11;
            let y = index / 11;
            let expected = if (1..10).contains(&x) {
                kernel[x - 1] * kernel[y] / 729.
            } else {
                0.
            };
            assert!((actual - expected).abs() < 1e-7);
        }
    }

    #[test]
    fn feather_leaves_exact_zero_outside_a_faint_edge() {
        let result = feather(vec![0., 1., 1.5e-16, 0., 0., 0.], 6, 1).unwrap();
        assert_eq!(&result[4..], &[0., 0.]);
    }

    #[test]
    fn feather_extends_edges_even_on_small_images() {
        for radius in [1, 2, 4, 17, 256] {
            for width in [1, 3, 9] {
                assert_eq!(feather(vec![0.375; 9], width, radius).unwrap(), [0.375; 9]);
            }
        }
        let ramp = feather(vec![0., 0., 1., 1.], 4, 256).unwrap();
        assert!(ramp.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!((ramp[0] + ramp[3] - 1.).abs() < 1e-6);
        assert!((ramp[1] + ramp[2] - 1.).abs() < 1e-6);
    }
}
