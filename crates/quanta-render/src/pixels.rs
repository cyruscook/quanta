use quanta_core::{Alpha, Error, InputDomain, Interpretation, QResult, Recipe, Transfer};
use quanta_io::{DecodedImage, DecodedPixels, RawLayout, RawPlane};

use crate::{
    SharpenSettings, checkpoint::WorkingPixels, extract_region, number, pixel_count,
    region_pixel_center,
};
use quanta_core::{Affine, CanvasGeometry, GeometryMap, GeometryTransform, Rect};
use std::sync::Arc;

pub(crate) fn allocate_pixels(length: usize) -> QResult<Vec<[f32; 4]>> {
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(length)
        .map_err(|_| allocation_error())?;
    pixels.resize(length, [0.0; 4]);
    Ok(pixels)
}

pub(crate) fn allocation_error() -> Error {
    Error::new(
        "render_error",
        "Insufficient memory for the requested pixel grid",
    )
    .field("resolution")
}

pub(crate) fn build_working_pixels(
    decoded: &DecodedImage,
    recipe: &Recipe,
) -> QResult<Vec<[f32; 4]>> {
    let input = &recipe.source.interpretation;
    match (&decoded.pixels, input.domain) {
        (
            DecodedPixels::Raster(samples),
            InputDomain::DisplayReferred | InputDomain::SceneLinear,
        ) => raster_working_pixels(
            samples,
            input,
            Rect {
                x: 0,
                y: 0,
                width: input.width,
                height: input.height,
            },
        ),
        (DecodedPixels::Raw(plane), InputDomain::Raw) => raw_working_pixels(plane, recipe),
        _ => Err(invalid_source(
            "Decoded pixel layout is incompatible with the recorded domain",
        )),
    }
}

pub(crate) fn bounded_raster_region(
    decoded: &DecodedImage,
    work: Rect,
) -> QResult<Option<Vec<[f32; 4]>>> {
    let input = &decoded.info.interpretation;
    let DecodedPixels::Raster(samples) = &decoded.pixels else {
        return Ok(None);
    };
    // Validate omitted samples too. Straight, unit-range samples cannot overflow
    // during the working transfer conversion or the certified pointwise operations.
    if samples.len() != pixel_count(input.width, input.height)?
        || !samples
            .iter()
            .all(|p| (0.0..=1.0).contains(&p[3]) && p[..3].iter().all(|v| (-1.0..=1.0).contains(v)))
    {
        return Ok(None);
    }
    raster_working_pixels(samples, input, work).map(Some)
}

fn raster_working_pixels(
    samples: &[[f32; 4]],
    input: &Interpretation,
    work: Rect,
) -> QResult<Vec<[f32; 4]>> {
    if samples.len() != pixel_count(input.width, input.height)? {
        return Err(invalid_source(
            "Decoded raster length does not match the recorded dimensions",
        ));
    }
    let mut output = allocate_pixels(pixel_count(work.width, work.height)?)?;
    // Standard JPEG and PNG samples reuse these exact scalar transfer results.
    // ICC and gamma-adjusted samples fall through unless their bits match a table entry.
    let srgb8 = (input.bit_depth <= 8 && input.transfer == Transfer::Srgb).then(|| {
        std::array::from_fn::<_, 256, _>(|index| {
            let sample = index as f32 / 255.0;
            (sample.to_bits(), srgb_to_linear(sample))
        })
    });
    let stride = input.width as usize;
    for (dy, row) in output.chunks_exact_mut(work.width as usize).enumerate() {
        let start = (work.y as usize + dy) * stride + work.x as usize;
        let samples = &samples[start..start + row.len()];
        for (source, pixel) in samples.iter().zip(row) {
            if !source.iter().all(|v| v.is_finite()) || !(0.0..=1.0).contains(&source[3]) {
                return Err(invalid_source(
                    "Decoded raster contains a nonfinite sample or invalid alpha",
                ));
            }
            let alpha = if input.alpha == Alpha::None {
                1.0
            } else {
                source[3]
            };
            let mut rgb = [source[0], source[1], source[2]];
            if input.alpha == Alpha::Premultiplied {
                rgb = if alpha > 0.0 {
                    rgb.map(|v| v / alpha)
                } else {
                    [0.0; 3]
                };
            }
            rgb = match input.transfer {
                Transfer::Srgb => rgb.map(|sample| {
                    if let Some(table) = &srgb8 {
                        let index = usize::from((sample * 255.0 + 0.5) as u8);
                        let (bits, linear) = table[index];
                        if sample.to_bits() == bits {
                            return linear;
                        }
                    }
                    srgb_to_linear(sample)
                }),
                Transfer::Linear => rgb,
            };
            if rgb.iter().any(|channel| !channel.is_finite()) {
                return Err(invalid_source(
                    "Raster conversion produced a nonfinite working sample",
                ));
            }
            *pixel = [rgb[0], rgb[1], rgb[2], alpha];
        }
    }
    Ok(output)
}

fn invalid_source(message: &str) -> Error {
    Error::new("invalid_source", message).field("source")
}

pub(crate) fn validate_raw(plane: &RawPlane, width: u32, height: u32) -> QResult<()> {
    let [left, top, right, bottom] = plane.active_area;
    if right.checked_sub(left) != Some(width)
        || bottom.checked_sub(top) != Some(height)
        || right > plane.width
        || bottom > plane.height
        || width == 0
        || height == 0
    {
        return Err(invalid_source(
            "Decoded RAW active area does not match the recorded source",
        ));
    }
    let valid_levels = |black: f32, white: f32| {
        black.is_finite() && white.is_finite() && black >= 0.0 && white > black
    };
    let channels = match plane.layout {
        RawLayout::Bayer(cfa) => {
            if width < 2
                || height < 2
                || cfa.iter().any(|&c| c > 2)
                || cfa.iter().filter(|&&c| c == 0).count() != 1
                || cfa.iter().filter(|&&c| c == 2).count() != 1
                || cfa[0] == cfa[1]
                || cfa[0] == cfa[2]
                || cfa[1] == cfa[3]
                || cfa[2] == cfa[3]
            {
                return Err(invalid_source("Unsupported Bayer pattern or active area"));
            }
            1
        }
        RawLayout::XTrans(pattern) => {
            if width < 6
                || height < 6
                || !quanta_io::valid_xtrans_pattern(pattern)
                || !plane.xtrans_black_levels.is_some_and(|black| {
                    black.into_iter().zip(pattern).all(|(levels, colors)| {
                        levels.into_iter().zip(colors).all(|(black, color)| {
                            valid_levels(black, plane.white_levels[color as usize])
                        })
                    })
                })
            {
                return Err(invalid_source(
                    "Invalid X-Trans pattern, active area, or site calibration",
                ));
            }
            1
        }
        RawLayout::LinearRgb => 3,
    };
    let expected = u64::from(plane.width)
        .checked_mul(u64::from(plane.height))
        .and_then(|count| count.checked_mul(channels));
    if expected != Some(plane.samples.len() as u64) {
        return Err(invalid_source(
            "Decoded RAW sample count does not match the plane layout",
        ));
    }
    if let RawLayout::Bayer(cfa) = plane.layout {
        for (site, color) in cfa.into_iter().enumerate() {
            let (black, white) = levels(plane, color as usize, Some(site));
            if !valid_levels(black, white) {
                return Err(invalid_source("Invalid Bayer-site black or white level"));
            }
        }
    } else {
        for channel in 0..3 {
            let (black, white) = levels(plane, channel, None);
            if !valid_levels(black, white) {
                return Err(invalid_source("Invalid RAW channel black or white level"));
            }
        }
    }
    if plane
        .as_shot_wb
        .iter()
        .any(|gain| !gain.is_finite() || *gain <= 0.0)
        || plane.camera_to_xyz.iter().flatten().any(|v| !v.is_finite())
    {
        return Err(invalid_source("Invalid RAW white balance or camera matrix"));
    }
    Ok(())
}

fn site_index(x: u32, y: u32) -> usize {
    ((y % 2) * 2 + x % 2) as usize
}

fn levels(plane: &RawPlane, channel: usize, site: Option<usize>) -> (f32, f32) {
    let black = site
        .and_then(|index| plane.bayer_black_levels.map(|levels| levels[index]))
        .unwrap_or(plane.black_levels[channel]);
    let white = site
        .and_then(|index| plane.bayer_white_levels.map(|levels| levels[index]))
        .unwrap_or(plane.white_levels[channel]);
    (black, white)
}

pub(crate) fn raw_site(plane: &RawPlane, x: u32, y: u32, channel: usize) -> (f32, f32, f32) {
    let index = y as usize * plane.width as usize + x as usize;
    let (index, site) = match plane.layout {
        RawLayout::Bayer(_) => (index, Some(site_index(x, y))),
        RawLayout::XTrans(_) => {
            let black =
                plane.xtrans_black_levels.as_ref().unwrap()[(y % 6) as usize][(x % 6) as usize];
            return (
                f32::from(plane.samples[index]),
                black,
                plane.white_levels[channel],
            );
        }
        RawLayout::LinearRgb => (index * 3 + channel, None),
    };
    let (black, white) = levels(plane, channel, site);
    (f32::from(plane.samples[index]), black, white)
}

fn raw_working_pixels(plane: &RawPlane, recipe: &Recipe) -> QResult<Vec<[f32; 4]>> {
    let input = &recipe.source.interpretation;
    validate_raw(plane, input.width, input.height)?;
    let count = pixel_count(input.width, input.height)?;
    let mut output = allocate_pixels(count)?;
    let mut white_balance = plane.as_shot_wb;
    for node in recipe
        .operations
        .iter()
        .filter(|node| node.kind == "white_balance")
    {
        for (gain, name) in white_balance.iter_mut().zip(["red", "green", "blue"]) {
            *gain *= number(node, name)? as f32;
        }
    }
    let highlights = recipe
        .operations
        .iter()
        .filter(|node| node.kind == "highlight_reconstruction")
        .map(|node| {
            Ok((
                node.version,
                number(node, "threshold")? as f32,
                number(node, "strength")? as f32,
            ))
        })
        .collect::<QResult<Vec<_>>>()?;
    let demosaic_node = recipe
        .operations
        .iter()
        .find(|node| node.kind == "demosaic");
    let recover_neighbors = highlights
        .iter()
        .any(|&(version, _, strength)| version == 2 && strength > 0.0);
    let [left, top, _, _] = plane.active_area;
    let coords = |index: usize| {
        (
            left + (index % input.width as usize) as u32,
            top + (index / input.width as usize) as u32,
        )
    };
    let finish = |pixel: &mut [f32; 4],
                  calibrated: [f32; 3],
                  neighborhood: Option<crate::raw_highlight::Neighborhood<'_>>|
     -> QResult<()> {
        let mut camera = std::array::from_fn(|c| calibrated[c] * white_balance[c]);
        for &(version, threshold, strength) in &highlights {
            if version == 1 {
                reconstruct_highlight(&mut camera, calibrated, threshold, strength);
            } else if let Some(neighborhood) = &neighborhood {
                neighborhood.reconstruct(&mut camera, white_balance, threshold, strength);
            }
        }
        let xyz = matrix(plane.camera_to_xyz, camera);
        let rgb = matrix(
            [
                [3.240_454_2, -1.537_138_5, -0.498_531_4],
                [-0.969_266, 1.876_010_8, 0.041_556],
                [0.055_643_4, -0.204_025_9, 1.057_225_2],
            ],
            xyz,
        );
        if rgb.iter().any(|value| !value.is_finite()) {
            return Err(invalid_source(
                "RAW calibration produced a nonfinite working sample",
            ));
        }
        *pixel = [rgb[0], rgb[1], rgb[2], 1.0];
        Ok(())
    };
    let camera_to_output = |pixel: &mut [f32; 4], camera: [f32; 3]| {
        if recover_neighbors {
            *pixel = [camera[0], camera[1], camera[2], 1.0];
            Ok(())
        } else {
            finish(pixel, camera, None)
        }
    };
    match (plane.layout, demosaic_node) {
        (RawLayout::Bayer(pattern), Some(node)) => {
            let suppression = number(node, "false_color_suppression")? as f32;
            crate::bayer::develop(plane, pattern, suppression, &mut output)?;
            if !recover_neighbors {
                for pixel in &mut output {
                    finish(pixel, [pixel[0], pixel[1], pixel[2]], None)?;
                }
            }
        }
        (_, Some(node)) => {
            return Err(Error::new(
                "unsupported_operation",
                "Demosaic requires a Bayer RAW source",
            )
            .field("type")
            .node(&node.id));
        }
        (RawLayout::XTrans(pattern), None) => {
            #[cfg(feature = "native")]
            crate::xtrans::develop(plane, pattern, &mut output, camera_to_output)?;
            #[cfg(not(feature = "native"))]
            {
                let _ = pattern;
                return Err(invalid_source(
                    "X-Trans development requires the native renderer",
                ));
            }
        }
        (layout, None) => {
            for (index, pixel) in output.iter_mut().enumerate() {
                let (x, y) = coords(index);
                let camera = match layout {
                    RawLayout::Bayer(cfa) => demosaic(plane, cfa, x, y),
                    RawLayout::LinearRgb => {
                        [0, 1, 2].map(|channel| calibrated(plane, x, y, channel))
                    }
                    RawLayout::XTrans(_) => unreachable!(),
                };
                camera_to_output(pixel, camera)?;
            }
        }
    }
    if recover_neighbors {
        crate::raw_highlight::finish_rows(plane, &mut output, |pixel, camera, neighborhood| {
            finish(pixel, camera, Some(neighborhood))
        })?;
    }
    Ok(output)
}

/// Estimates neutral working detail only for channels clipped in the calibrated camera sample.
fn reconstruct_highlight(
    camera: &mut [f32; 3],
    calibrated: [f32; 3],
    threshold: f32,
    strength: f32,
) {
    if strength == 0.0 {
        return;
    }
    let clipped = calibrated.map(|channel| channel >= threshold);
    let remaining = clipped.iter().filter(|&&clip| !clip).count();
    if remaining == 0 || remaining == 3 {
        return;
    }
    let estimate = camera
        .iter()
        .zip(clipped)
        .filter_map(|(&channel, clip)| (!clip).then_some(channel))
        .sum::<f32>()
        / remaining as f32;
    for (channel, clip) in camera.iter_mut().zip(clipped) {
        if clip {
            *channel += (estimate - *channel) * strength;
        }
    }
}

fn matrix(matrix: [[f32; 3]; 3], [x, y, z]: [f32; 3]) -> [f32; 3] {
    matrix.map(|[a, b, c]| a * x + b * y + c * z)
}

pub(crate) fn calibrated(plane: &RawPlane, x: u32, y: u32, channel: usize) -> f32 {
    let (value, black, white) = raw_site(plane, x, y, channel);
    ((value - black) / (white - black)).clamp(0.0, 1.0)
}

fn demosaic(plane: &RawPlane, cfa: [u8; 4], x: u32, y: u32) -> [f32; 3] {
    let [left, top, right, bottom] = plane.active_area;
    let known = cfa[site_index(x, y)] as usize;
    let mut sums = [0.0; 3];
    let mut counts = [0.0; 3];
    for ny in y.saturating_sub(1).max(top)..=y.saturating_add(1).min(bottom - 1) {
        for nx in x.saturating_sub(1).max(left)..=x.saturating_add(1).min(right - 1) {
            let channel = cfa[site_index(nx, ny)] as usize;
            if channel != known {
                sums[channel] += calibrated(plane, nx, ny, channel);
                counts[channel] += 1.0;
            }
        }
    }
    sums[known] = calibrated(plane, x, y, known);
    counts[known] = 1.0;
    [0, 1, 2].map(|channel| sums[channel] / counts[channel])
}

pub(crate) fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        libm::powf((value + 0.055) / 1.055, 2.4)
    }
}

pub(crate) fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.0031308 {
        12.92 * value
    } else {
        1.055 * libm::powf(value, 1.0 / 2.4) - 0.055
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PixelBounds {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

pub(crate) fn resize(
    pixels: &[[f32; 4]],
    source_width: u32,
    geometry: &CanvasGeometry,
    region: Rect,
    source_to_full: Affine,
    area_reduction: bool,
) -> QResult<Vec<[f32; 4]>> {
    let canvas_to_source = geometry
        .source_to_canvas
        .inverse()
        .ok_or_else(invalid_geometry)?;
    let corner = canvas_to_source.point([0.0, 0.0]);
    let opposite = canvas_to_source.point([f64::from(geometry.width), f64::from(geometry.height)]);
    let bounds = PixelBounds {
        left: corner[0].min(opposite[0]) as u32,
        top: corner[1].min(opposite[1]) as u32,
        right: corner[0].max(opposite[0]) as u32,
        bottom: corner[1].max(opposite[1]) as u32,
    };
    let inverse = source_to_full.inverse().ok_or_else(invalid_geometry)?;
    let mut result = allocate_pixels(pixel_count(region.width, region.height)?)?;
    for (index, pixel) in result.iter_mut().enumerate() {
        let point = inverse.point(region_pixel_center(index, region));
        *pixel = if area_reduction {
            let [a, b, _, d, e, _] = inverse.0;
            sample_area(
                pixels,
                source_width,
                bounds,
                point,
                [a.abs() + b.abs(), d.abs() + e.abs()],
            )
        } else {
            sample_bilinear(pixels, source_width, bounds, point)
        };
    }
    Ok(result)
}

fn invalid_geometry() -> Error {
    Error::new(
        "frame_mismatch",
        "The geometry has no unambiguous source mapping",
    )
    .field("frame")
}

pub(crate) fn resize_mapped(
    mut pixels: WorkingPixels,
    map: &GeometryMap,
    region: Rect,
    area_reduction: bool,
) -> QResult<Vec<[f32; 4]>> {
    let steps = map.steps.iter().filter(|step| {
        !(step.input == step.output && matches!(
            step.transform, GeometryTransform::Affine { coefficients } if Affine(coefficients) == Affine::IDENTITY
        ))
    });
    let mut steps = steps.peekable();
    while let Some(step) = steps.next() {
        let [input_width, input_height] = step.input;
        let [width, height] = step.output;
        let inverse_affine = if let GeometryTransform::Affine { coefficients } = step.transform {
            Some(
                Affine(coefficients)
                    .inverse()
                    .ok_or_else(invalid_geometry)?,
            )
        } else {
            None
        };
        let bounds = PixelBounds {
            left: 0,
            top: 0,
            right: input_width,
            bottom: input_height,
        };
        let final_step = steps.peek().is_none();
        let work = if final_step {
            region
        } else {
            Rect {
                x: 0,
                y: 0,
                width,
                height,
            }
        };
        let mut output = allocate_pixels(pixel_count(work.width, work.height)?)?;
        for (index, pixel) in output.iter_mut().enumerate() {
            let center = region_pixel_center(index, work);
            let source = if let Some(inverse) = inverse_affine {
                let source = inverse.point(center);
                crate::geometry::contains(input_width, input_height, source).then_some(source)
            } else {
                step.to_input(center)
            };
            if let Some(source) = source {
                *pixel = if area_reduction && final_step {
                    // A reduction always appends a canvas-to-delivery scaling step.
                    sample_area(
                        &pixels,
                        input_width,
                        bounds,
                        source,
                        [
                            f64::from(input_width) / f64::from(width),
                            f64::from(input_height) / f64::from(height),
                        ],
                    )
                } else {
                    sample_bilinear(&pixels, input_width, bounds, source)
                };
            }
        }
        if final_step {
            return Ok(output);
        }
        pixels = Arc::new(output);
    }
    let [width, height] = map.steps[0].input;
    extract_region(
        pixels,
        Rect {
            x: 0,
            y: 0,
            width,
            height,
        },
        region,
    )
}

/// Integrate a delivery pixel's footprint in linear light. Unit width extends
/// shrinking-only box filtering to bilinear interpolation on any enlarged axis.
fn sample_area(
    pixels: &[[f32; 4]],
    width: u32,
    bounds: PixelBounds,
    [x, y]: [f64; 2],
    footprint: [f64; 2],
) -> [f32; 4] {
    let [rx, ry] = footprint.map(|v| 0.5 * v.max(1.0));
    let left = (x - rx).max(f64::from(bounds.left));
    let right = (x + rx).min(f64::from(bounds.right));
    let top = (y - ry).max(f64::from(bounds.top));
    let bottom = (y + ry).min(f64::from(bounds.bottom));
    let mut sums = [0.0; 4];
    for row in top.floor() as u32..bottom.ceil() as u32 {
        let dy = bottom.min(f64::from(row + 1)) - top.max(f64::from(row));
        for col in left.floor() as u32..right.ceil() as u32 {
            let dx = right.min(f64::from(col + 1)) - left.max(f64::from(col));
            let sample = pixels[row as usize * width as usize + col as usize];
            let visible = dx * dy * f64::from(sample[3]);
            for c in 0..3 {
                sums[c] += visible * f64::from(sample[c]);
            }
            sums[3] += visible;
        }
    }
    if sums[3] <= 0.0 {
        return [0.0; 4];
    }
    let area = (right - left) * (bottom - top);
    [
        (sums[0] / sums[3]) as f32,
        (sums[1] / sums[3]) as f32,
        (sums[2] / sums[3]) as f32,
        (sums[3] / area).clamp(0.0, 1.0) as f32,
    ]
}

pub(crate) fn sample_bilinear(
    pixels: &[[f32; 4]],
    width: u32,
    bounds: PixelBounds,
    [x, y]: [f64; 2],
) -> [f32; 4] {
    let x = (x - 0.5).clamp(f64::from(bounds.left), f64::from(bounds.right - 1));
    let y = (y - 0.5).clamp(f64::from(bounds.top), f64::from(bounds.bottom - 1));
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = (
        (x0 + 1).min(bounds.right as usize - 1),
        (y0 + 1).min(bounds.bottom as usize - 1),
    );
    let (tx, ty) = (x - x0 as f64, y - y0 as f64);
    let width = width as usize;
    if tx == 0.0 && ty == 0.0 {
        return pixels[y0 * width + x0];
    }
    let weights = [
        (1.0 - tx) * (1.0 - ty),
        tx * (1.0 - ty),
        (1.0 - tx) * ty,
        tx * ty,
    ];
    let neighbors = [
        pixels[y0 * width + x0],
        pixels[y0 * width + x1],
        pixels[y1 * width + x0],
        pixels[y1 * width + x1],
    ];
    let mut sums = [0.0; 4];
    for (pixel, weight) in neighbors.into_iter().zip(weights) {
        let visible_weight = weight * f64::from(pixel[3]);
        for channel in 0..3 {
            sums[channel] += f64::from(pixel[channel]) * visible_weight;
        }
        sums[3] += visible_weight;
    }
    if sums[3] > 0.0 {
        [
            (sums[0] / sums[3]) as f32,
            (sums[1] / sums[3]) as f32,
            (sums[2] / sums[3]) as f32,
            sums[3].clamp(0.0, 1.0) as f32,
        ]
    } else {
        [0.0; 4]
    }
}

pub(crate) fn sharpen(
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    settings: &SharpenSettings,
    bounded: bool,
) -> QResult<()> {
    if !settings.is_active() {
        return Ok(());
    }
    let update = |pixel: &mut [f32; 4], sum: [f64; 4]| {
        if sum[3] > 0.0 && pixel[3] > 0.0 {
            for (channel, &blur) in pixel[..3].iter_mut().zip(&sum[..3]) {
                let original = f64::from(*channel);
                let detail = original - blur / sum[3];
                *channel = (original + f64::from(settings.amount) * detail).clamp(0.0, 1.0) as f32;
            }
        }
    };
    let rx = settings.radius_x as usize;
    let ry = settings.radius_y as usize;
    let scratch_rows = sharpen_scratch_rows(height, settings.radius_y, bounded);
    if scratch_rows < height as usize {
        sharpen_rows(
            pixels,
            width as usize,
            height as usize,
            rx,
            ry,
            scratch_rows,
            update,
        )
    } else {
        box_neighborhood(pixels, width, height, rx, ry, |pixel, _, sum| {
            update(pixel, sum);
            Ok(())
        })
    }
}

pub(crate) fn sharpen_scratch_rows(height: u32, radius_y: u32, bounded: bool) -> usize {
    if bounded {
        (radius_y as usize * 2 + 2).min(height as usize)
    } else {
        height as usize
    }
}

fn sharpen_rows(
    pixels: &mut [[f32; 4]],
    width: usize,
    height: usize,
    rx: usize,
    ry: usize,
    scratch_rows: usize,
    update: impl Fn(&mut [f32; 4], [f64; 4]),
) -> QResult<()> {
    let mut scratch = Vec::new();
    scratch
        .try_reserve_exact(width * scratch_rows)
        .map_err(|_| allocation_error())?;
    scratch.resize(width * scratch_rows, [0.0; 4]);
    let (sums, window) = scratch.split_at_mut(width);
    let window_rows = scratch_rows - 1;
    let slot = |row| {
        let start = (row % window_rows) * width;
        start..start + width
    };
    let input = |row| {
        let start = row * width;
        start..start + width
    };
    let enter = |y, source: &[[f32; 4]], window: &mut [[f64; 4]], sums: &mut [[f64; 4]]| {
        for ((entry, sum), value) in window[slot(y)]
            .iter_mut()
            .zip(sums)
            .zip(horizontal_sums(&source[input(y)], rx))
        {
            *entry = value;
            accumulate(sum, value, 1.0);
        }
    };
    for y in 0..=ry {
        enter(y, pixels, window, sums);
    }
    for y in 0..height {
        for (pixel, &sum) in pixels[input(y)].iter_mut().zip(sums.iter()) {
            update(pixel, sum);
        }
        // Every incoming row is still unmodified. Remove the old row before
        // recycling its storage to keep the reference's subtraction/addition order.
        if y >= ry {
            for (sum, &old) in sums.iter_mut().zip(&window[slot(y - ry)]) {
                accumulate(sum, old, -1.0);
            }
        }
        let next = y + ry + 1;
        if next < height {
            enter(next, pixels, window, sums);
        }
    }
    Ok(())
}

pub(crate) fn box_neighborhood(
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    rx: usize,
    ry: usize,
    mut update: impl FnMut(&mut [f32; 4], usize, [f64; 4]) -> QResult<()>,
) -> QResult<()> {
    let (width, height) = (width as usize, height as usize);
    let mut horizontal = Vec::new();
    horizontal
        .try_reserve_exact(pixels.len())
        .map_err(|_| allocation_error())?;
    for row in pixels.chunks_exact(width) {
        horizontal.extend(horizontal_sums(row, rx));
    }
    for x in 0..width {
        let mut sum = [0.0; 4];
        for y in 0..=ry.min(height - 1) {
            accumulate(&mut sum, horizontal[y * width + x], 1.0);
        }
        for y in 0..height {
            let index = y * width + x;
            update(&mut pixels[index], index, sum)?;
            if y >= ry {
                accumulate(&mut sum, horizontal[(y - ry) * width + x], -1.0);
            }
            if y + ry + 1 < height {
                accumulate(&mut sum, horizontal[(y + ry + 1) * width + x], 1.0);
            }
        }
    }
    Ok(())
}

fn horizontal_sums(row: &[[f32; 4]], rx: usize) -> impl Iterator<Item = [f64; 4]> + '_ {
    let mut sum = [0.0; 4];
    for pixel in &row[..=(rx.min(row.len() - 1))] {
        accumulate(&mut sum, associated(*pixel), 1.0);
    }
    (0..row.len()).map(move |x| {
        let current = sum;
        if x >= rx {
            accumulate(&mut sum, associated(row[x - rx]), -1.0);
        }
        if let Some(pixel) = row.get(x + rx + 1) {
            accumulate(&mut sum, associated(*pixel), 1.0);
        }
        current
    })
}

pub(crate) fn associated(pixel: [f32; 4]) -> [f64; 4] {
    let alpha = f64::from(pixel[3]);
    [
        f64::from(pixel[0]) * alpha,
        f64::from(pixel[1]) * alpha,
        f64::from(pixel[2]) * alpha,
        alpha,
    ]
}

pub(crate) fn accumulate(sum: &mut [f64; 4], value: [f64; 4], sign: f64) {
    for (channel, value) in sum.iter_mut().zip(value) {
        *channel += sign * value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_sharpen_preserves_reference_bits_across_window_reuse() {
        for width in [1, 5, 19] {
            for height in [1, 5, 17, 70] {
                let input = (0..width * height)
                    .map(|index| {
                        let value = ((index * 173 + 31) % 391) as f32 / 391.0;
                        [
                            value,
                            value / 32768.0,
                            value * 0.85,
                            (index % 11) as f32 / 10.0,
                        ]
                    })
                    .collect::<Vec<_>>();
                for (radius_x, radius_y) in [(0, 0), (0, 7), (7, 0), (1, 2), (21, 12)] {
                    let settings = SharpenSettings {
                        amount: 1.7,
                        radius_x,
                        radius_y,
                    };
                    let mut reference = input.clone();
                    sharpen(&mut reference, width, height, &settings, false).unwrap();
                    let mut bounded = input.clone();
                    sharpen(&mut bounded, width, height, &settings, true).unwrap();
                    assert_eq!(crate::pack_pixels(&bounded), crate::pack_pixels(&reference));
                }
            }
        }
        assert_eq!(sharpen_scratch_rows(4096, 20, true), 42);
        assert_eq!(sharpen_scratch_rows(16, 20, true), 16);
    }
}
