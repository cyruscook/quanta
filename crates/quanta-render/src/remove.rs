use quanta_core::{Error, MAX_REMOVE_DONOR_REGIONS, QResult, RemoveDonorRegion};

use crate::pixels::allocation_error;

const PATCH: usize = 7;
const CONTEXT_RADIUS: i32 = 6;
const GUIDE_SEARCH_RADIUS: i32 = 127;
const DONOR_POOL: usize = 128;
const CONTEXT_SAMPLES: usize = 32;
const DONOR: u8 = 1;
const PENDING: u8 = 2;
const FEATHERED: u8 = 4;
const KNOWN: u8 = 8;
const INACTIVE_TILE: u32 = u32::MAX;
const PENDING_TILE: u32 = u32::MAX - 1;
const QUEUED_TILE: u32 = u32::MAX - 2;

/// A classification byte and two u32 entries per 7×7 tile. For grids with a dimension of
/// at least four pixels, the number of tiles is at most one quarter of the pixel count.
pub const REMOVE_SCRATCH_BYTES_PER_PIXEL: usize = 3;
/// Tile rounding on tiny grids plus the bounded donor pools, guides and patch workspace.
pub const REMOVE_FIXED_SCRATCH_BYTES: usize = 32 * 1024;

type Point = [i32; 2];
type Region = usize;
// Use the high bits of the existing per-pixel flags for the assigned target region.
const REGION_SHIFT: u32 = 4;
const _: () = assert!(MAX_REMOVE_DONOR_REGIONS < 1 << REGION_SHIFT);

pub(crate) struct RemoveMasks<'a> {
    pub target: &'a str,
    pub sampling: Option<&'a str>,
    pub protection: Option<&'a str>,
    pub regions: &'a [RemoveDonorRegion],
    pub coverage: &'a dyn Fn(&str, [f64; 2]) -> f32,
}

impl RemoveMasks<'_> {
    fn target_region(&self, point: [f64; 2]) -> Region {
        self.regions
            .iter()
            .position(|region| (self.coverage)(&region.target_mask, point) > 0.0)
            .map_or(0, |index| index + 1)
    }

    fn allows_donor(&self, region: Region, point: [f64; 2]) -> bool {
        let sampling = if region == 0 {
            self.sampling
        } else {
            Some(self.regions[region - 1].sampling_mask.as_str())
        };
        sampling.is_none_or(|mask| (self.coverage)(mask, point) > 0.0)
    }
}

pub(crate) fn apply_remove(
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    masks: RemoveMasks<'_>,
    guides: &[Vec<[f64; 2]>],
    grain: f32,
) -> QResult<()> {
    // Donor indices share the tile state storage, and patch searches use signed coordinates.
    if pixels.len() > QUEUED_TILE as usize
        || width.max(height) > (i32::MAX - GUIDE_SEARCH_RADIUS) as u32
    {
        return Err(Error::new(
            "unsupported_dimensions",
            "The Remove operation cannot address this pixel grid",
        )
        .field("resolution"));
    }
    let grid = Grid { width, height };
    let mut flags = filled_vec(pixels.len(), 0u8)?;
    let mut donors = Vec::new();
    donors
        .try_reserve_exact(masks.regions.len() + 1)
        .map_err(|_| allocation_error())?;
    donors.resize_with(masks.regions.len() + 1, Donors::new);
    let mut active = [false; MAX_REMOVE_DONOR_REGIONS + 1];
    let mut bounds = [width as i32, height as i32, -1, -1];
    for (index, (pixel, flags)) in pixels.iter().zip(&mut flags).enumerate() {
        let point = grid.point(index);
        let position = center(point);
        let target = (masks.coverage)(masks.target, position);
        *flags = if masks
            .protection
            .is_some_and(|mask| (masks.coverage)(mask, position) > 0.0)
        {
            0
        } else if target > 0.0 {
            bounds[0] = bounds[0].min(point[0]);
            bounds[1] = bounds[1].min(point[1]);
            bounds[2] = bounds[2].max(point[0]);
            bounds[3] = bounds[3].max(point[1]);
            let region = masks.target_region(position);
            active[region] = true;
            let feather = if target < 1.0 { FEATHERED } else { 0 };
            PENDING | feather | ((region as u8) << REGION_SHIFT)
        } else if pixel[3] > 0.0 {
            let default_donor = masks.allows_donor(0, position);
            if default_donor {
                donors[0].push(index);
            }
            if default_donor || !masks.regions.is_empty() {
                DONOR | KNOWN
            } else {
                KNOWN
            }
        } else {
            0
        };
    }
    if bounds[2] < 0 {
        return Ok(());
    }
    for (region, pool) in donors.iter_mut().enumerate() {
        if !active[region] {
            continue;
        }
        if region != 0 {
            for (index, _) in flags
                .iter()
                .enumerate()
                .filter(|(_, flags)| **flags & DONOR != 0)
            {
                if masks.allows_donor(region, center(grid.point(index))) {
                    pool.push(index);
                }
            }
        }
        if pool.count == 0 {
            let (field, message) = if region == 0 {
                (
                    "params.sampling_mask".into(),
                    "Remove needs at least one visible source pixel outside the target and protection masks and inside the sampling mask, when provided",
                )
            } else {
                (
                    format!("params.donor_regions[{}].sampling_mask", region - 1),
                    "The donor region needs a visible source pixel inside its sampling mask and outside the entire target and protection masks",
                )
            };
            return Err(Error::new("remove_no_donors", message).field(field));
        }
    }

    let segments = segments(guides)?;
    let tiles = Tiles::new(bounds);
    let count = tiles.columns * tiles.rows;
    let mut matches = filled_vec(count, INACTIVE_TILE)?;
    let mut queue = Vec::new();
    queue
        .try_reserve_exact(count)
        .map_err(|_| allocation_error())?;
    for (tile, matched) in matches.iter_mut().enumerate() {
        let anchor = tiles.anchor(tile);
        if tiles.core(grid, tile).any(|(_, i)| flags[i] & PENDING != 0) {
            if grid
                .patch(anchor, CONTEXT_RADIUS)
                .any(|(_, i)| flags[i] & KNOWN != 0)
            {
                *matched = QUEUED_TILE;
                queue.push(tile as u32);
            } else {
                *matched = PENDING_TILE;
            }
        }
    }

    // Process patches inward from known context. An island entirely surrounded by
    // protected or transparent pixels starts with an empty context and uses the donor pool.
    let mut state = Fill {
        grid,
        pixels,
        flags,
        donors,
        masks,
        segments,
        grain,
    };
    let mut next = 0;
    let mut start = 0;
    loop {
        if next == queue.len() {
            let Some(offset) = matches[start..]
                .iter()
                .position(|&tile| tile == PENDING_TILE)
            else {
                break;
            };
            let tile = start + offset;
            matches[tile] = QUEUED_TILE;
            queue.push(tile as u32);
            start = tile + 1;
        }
        let tile = queue[next] as usize;
        next += 1;
        let neighbors = tiles.neighbors(tile);
        let matched = state.paint(tile, neighbors, &tiles, &matches);
        matches[tile] = matched as u32;
        for neighbor in neighbors.into_iter().flatten() {
            if matches[neighbor] == PENDING_TILE {
                matches[neighbor] = QUEUED_TILE;
                queue.push(neighbor as u32);
            }
        }
    }
    Ok(())
}

fn filled_vec<T: Copy>(count: usize, value: T) -> QResult<Vec<T>> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| allocation_error())?;
    values.resize(count, value);
    Ok(values)
}

fn center(point: Point) -> [f64; 2] {
    point.map(|coordinate| f64::from(coordinate) + 0.5)
}

#[derive(Clone, Copy)]
struct Grid {
    width: u32,
    height: u32,
}

impl Grid {
    fn point(self, index: usize) -> Point {
        let width = self.width as usize;
        [(index % width) as i32, (index / width) as i32]
    }

    fn index(self, [x, y]: Point) -> Option<usize> {
        ((x as u32) < self.width && (y as u32) < self.height)
            .then(|| y as usize * self.width as usize + x as usize)
    }

    fn patch(self, [x, y]: Point, radius: i32) -> impl Iterator<Item = (Point, usize)> {
        let left = (x - radius).max(0);
        let right = (x + radius + 1).min(self.width as i32);
        let top = (y - radius).max(0);
        let bottom = (y + radius + 1).min(self.height as i32);
        self.region([x, y], left, top, right, bottom)
    }

    fn region(
        self,
        [x, y]: Point,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    ) -> impl Iterator<Item = (Point, usize)> {
        (top..bottom).flat_map(move |row| {
            (left..right).map(move |column| {
                (
                    [column - x, row - y],
                    row as usize * self.width as usize + column as usize,
                )
            })
        })
    }
}

struct Tiles {
    origin: Point,
    end: Point,
    columns: usize,
    rows: usize,
}

impl Tiles {
    fn new([left, top, right, bottom]: [i32; 4]) -> Self {
        Self {
            origin: [left, top],
            end: [right + 1, bottom + 1],
            columns: ((right - left + 1) as usize).div_ceil(PATCH),
            rows: ((bottom - top + 1) as usize).div_ceil(PATCH),
        }
    }

    fn anchor(&self, tile: usize) -> Point {
        let [left, top] = self.origin(tile);
        let radius = (PATCH / 2) as i32;
        [
            (left + radius).min(self.end[0] - 1),
            (top + radius).min(self.end[1] - 1),
        ]
    }

    fn origin(&self, tile: usize) -> Point {
        [
            self.origin[0] + (tile % self.columns * PATCH) as i32,
            self.origin[1] + (tile / self.columns * PATCH) as i32,
        ]
    }

    fn core(&self, grid: Grid, tile: usize) -> impl Iterator<Item = (Point, usize)> {
        let [left, top] = self.origin(tile);
        grid.region(
            self.anchor(tile),
            left,
            top,
            (left + PATCH as i32).min(self.end[0]),
            (top + PATCH as i32).min(self.end[1]),
        )
    }

    fn neighbors(&self, tile: usize) -> [Option<usize>; 4] {
        let x = tile % self.columns;
        [
            (x > 0).then(|| tile - 1),
            (x + 1 < self.columns).then_some(tile + 1),
            (tile >= self.columns).then(|| tile - self.columns),
            (tile + self.columns < self.columns * self.rows).then_some(tile + self.columns),
        ]
    }
}

struct Donors {
    indices: [u32; DONOR_POOL],
    count: usize,
}

impl Donors {
    fn new() -> Self {
        Self {
            indices: [0; DONOR_POOL],
            count: 0,
        }
    }

    fn push(&mut self, index: usize) {
        // Stable reservoir sampling gives large images and sparse restrictions the same
        // bounded search cost and avoids favoring a particular corner of the image.
        let slot = if self.count < DONOR_POOL {
            self.count
        } else {
            scramble(self.count as u32) as usize % (self.count + 1)
        };
        if slot < DONOR_POOL {
            self.indices[slot] = index as u32;
        }
        self.count += 1;
    }

    fn candidates(&self, tile: Point) -> impl Iterator<Item = usize> + '_ {
        let count = self.count.min(DONOR_POOL);
        let start = scramble(tile[0] as u32 ^ (tile[1] as u32).rotate_left(16)) as usize % count;
        (0..count.min(12)).map(move |i| self.indices[(start + i) % count] as usize)
    }
}

fn scramble(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^ (value >> 16)
}

struct Segment {
    start: [f64; 2],
    direction: [f64; 2],
    length: f64,
}

impl Segment {
    fn components(&self, point: [f64; 2]) -> [f64; 2] {
        let x = point[0] - self.start[0];
        let y = point[1] - self.start[1];
        let [dx, dy] = self.direction;
        [x * dx + y * dy, y * dx - x * dy]
    }
}

fn segments(guides: &[Vec<[f64; 2]>]) -> QResult<Vec<Segment>> {
    let mut result = Vec::new();
    let count = guides
        .iter()
        .map(|guide| guide.len().saturating_sub(1))
        .sum();
    result
        .try_reserve_exact(count)
        .map_err(|_| allocation_error())?;
    for guide in guides {
        for pair in guide.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let [x, y] = [b[0] - a[0], b[1] - a[1]];
            let length = libm::hypot(x, y);
            if length > 0.0 {
                result.push(Segment {
                    start: a,
                    direction: [x / length, y / length],
                    length,
                });
            }
        }
    }
    Ok(result)
}

struct Guidance<'a> {
    segment: &'a Segment,
    normal: f64,
    strength: f64,
}

fn guidance(segments: &[Segment], anchor: Point) -> Option<Guidance<'_>> {
    const RANGE: f64 = 16.0;
    let point = center(anchor);
    let mut best_distance = RANGE * RANGE;
    let mut best = None;
    for segment in segments {
        let [along, normal] = segment.components(point);
        let overrun = (-along).max(along - segment.length).max(0.0);
        let distance = normal * normal + overrun * overrun;
        if distance < best_distance {
            best_distance = distance;
            // Preserve the marked edge while leaving nearby, unrelated details to context.
            let proximity = 1.0 - distance.sqrt() / RANGE;
            best = Some(Guidance {
                segment,
                normal,
                strength: proximity * proximity,
            });
        }
    }
    best
}

impl Guidance<'_> {
    fn score(&self, donor: Point) -> f32 {
        let [_, normal] = self.segment.components(center(donor));
        // Matching signed normal offsets transports the edge parallel to the guide.
        let normal_difference = (normal - self.normal).abs();
        (self.strength * 0.29 * (normal_difference / 5.0).min(2.0)) as f32
    }
}

fn shifted([x, y]: Point, [dx, dy]: Point) -> Point {
    [x + dx, y + dy]
}

fn difference([x, y]: Point, [ox, oy]: Point) -> Point {
    [x - ox, y - oy]
}

struct Fill<'a> {
    grid: Grid,
    pixels: &'a mut [[f32; 4]],
    flags: Vec<u8>,
    donors: Vec<Donors>,
    masks: RemoveMasks<'a>,
    segments: Vec<Segment>,
    grain: f32,
}

#[derive(Clone, Copy)]
struct Sample {
    offset: Point,
    rgb: [f32; 4],
}

struct Search<'a> {
    anchor: Point,
    region: Region,
    target: &'a [Point],
    context: &'a [Sample],
    guide: Option<Guidance<'a>>,
    best: Option<(f32, usize)>,
}

impl Search<'_> {
    fn consider(&mut self, fill: &Fill<'_>, point: Point) {
        let Some(index) = fill.grid.index(point) else {
            return;
        };
        if !fill.is_donor(self.region, index)
            || self.best.is_some_and(|(_, previous)| previous == index)
        {
            return;
        }
        let [dx, dy] = difference(point, self.anchor);
        let distance = (dx as f32 * dx as f32 + dy as f32 * dy as f32).sqrt();
        let mut score = 0.014 * distance / (24.0 + distance);
        if let Some(guide) = &self.guide {
            score += guide.score(point);
        }
        if !self.context.is_empty() {
            let mut penalty = 0.0;
            for sample in self.context {
                penalty += fill
                    .donor_at(self.region, shifted(point, sample.offset))
                    .map_or(0.14, |other| color_distance(sample.rgb, fill.pixels[other]));
            }
            score += penalty / self.context.len() as f32;
        }
        if self.best.is_some_and(|(best, _)| best <= score) {
            return;
        }
        if self
            .target
            .iter()
            .all(|&offset| fill.donor_at(self.region, shifted(point, offset)).is_some())
        {
            self.best = Some((score, index));
        }
    }
}

impl Fill<'_> {
    fn is_donor(&self, region: Region, index: usize) -> bool {
        self.flags[index] & DONOR != 0
            && (self.masks.regions.is_empty()
                || self
                    .masks
                    .allows_donor(region, center(self.grid.point(index))))
    }

    fn donor_at(&self, region: Region, point: Point) -> Option<usize> {
        self.grid.index(point).filter(|&i| self.is_donor(region, i))
    }

    fn paint(
        &mut self,
        tile: usize,
        neighbors: [Option<usize>; 4],
        tiles: &Tiles,
        matches: &[u32],
    ) -> usize {
        let anchor = tiles.anchor(tile);
        let mut context = [Sample {
            offset: [0, 0],
            rgb: [0.0; 4],
        }; CONTEXT_SAMPLES];
        let mut known = 0;
        for (offset, index) in self.grid.patch(anchor, CONTEXT_RADIUS) {
            if self.flags[index] & KNOWN == 0 {
                continue;
            }
            // Retain a deterministic spread even when the entire surround is known.
            let slot = if known < context.len() {
                known
            } else {
                scramble(known as u32) as usize % (known + 1)
            };
            if slot < context.len() {
                context[slot] = Sample {
                    offset,
                    rgb: self.pixels[index],
                };
            }
            known += 1;
        }
        let context = &context[..known.min(CONTEXT_SAMPLES)];
        let mut regions = 0u16;
        for (_, index) in tiles.core(self.grid, tile) {
            let flags = self.flags[index];
            if flags & PENDING != 0 {
                regions |= 1 << (flags >> REGION_SHIFT);
            }
        }
        let mut matched = INACTIVE_TILE as usize;
        let mut largest = 0;
        while regions != 0 {
            let region = regions.trailing_zeros() as usize;
            regions &= regions - 1;
            let mut target = [[0, 0]; PATCH * PATCH];
            let mut target_count = 0;
            for (offset, index) in tiles.core(self.grid, tile) {
                let flags = self.flags[index];
                if flags & PENDING != 0 && (flags >> REGION_SHIFT) as usize == region {
                    target[target_count] = offset;
                    target_count += 1;
                }
            }
            let search = Search {
                anchor,
                region,
                target: &target[..target_count],
                context,
                guide: guidance(&self.segments, anchor),
                best: None,
            };
            let (donor, coherent) = self.match_patch(search, tiles, matches, neighbors);
            self.paint_patch(anchor, region, &target[..target_count], donor, coherent);
            if target_count > largest {
                largest = target_count;
                matched = donor;
            }
        }
        matched
    }

    fn match_patch(
        &self,
        mut search: Search<'_>,
        tiles: &Tiles,
        matches: &[u32],
        neighbors: [Option<usize>; 4],
    ) -> (usize, bool) {
        let anchor = search.anchor;
        // Propagate translations that worked in neighboring patches, then look locally
        // and sample the region's donor pool. All candidates come from the immutable source.
        for neighbor in neighbors.into_iter().flatten() {
            let matched = matches[neighbor] as usize;
            if matched < self.pixels.len() {
                search.consider(
                    self,
                    shifted(
                        self.grid.point(matched),
                        difference(anchor, tiles.anchor(neighbor)),
                    ),
                );
            }
        }
        for distance in [5, 9, 15, 25, 41, 67] {
            for direction in [
                [-1, -1],
                [0, -1],
                [1, -1],
                [-1, 0],
                [1, 0],
                [-1, 1],
                [0, 1],
                [1, 1],
            ] {
                search.consider(
                    self,
                    shifted(anchor, [direction[0] * distance, direction[1] * distance]),
                );
            }
        }
        if let Some(direction) = search.guide.as_ref().map(|guide| guide.segment.direction) {
            for distance in [
                -GUIDE_SEARCH_RADIUS,
                -77,
                -47,
                -29,
                -17,
                -10,
                -6,
                6,
                10,
                17,
                29,
                47,
                77,
                GUIDE_SEARCH_RADIUS,
            ] {
                let offset = direction.map(|axis| (axis * f64::from(distance)).round() as i32);
                search.consider(self, shifted(anchor, offset));
            }
        }
        for index in self.donors[search.region].candidates(anchor) {
            search.consider(self, self.grid.point(index));
        }
        if let Some((_, best)) = search.best {
            let best = self.grid.point(best);
            for [dx, dy] in [
                [-1, 0],
                [1, 0],
                [0, -1],
                [0, 1],
                [-2, 0],
                [2, 0],
                [0, -2],
                [0, 2],
            ] {
                search.consider(self, shifted(best, [dx, dy]));
            }
        }

        // Very thin sampling masks may contain no complete patch. Reuse an allowed sample
        // wherever the fallback translation runs outside the available donor pixels.
        search.best.map_or_else(
            || (self.fallback(&search), false),
            |(_, index)| (index, true),
        )
    }

    fn paint_patch(
        &mut self,
        anchor: Point,
        region: Region,
        target: &[Point],
        matched: usize,
        coherent: bool,
    ) {
        let donor = self.grid.point(matched);
        for &offset in target {
            let position = shifted(anchor, offset);
            let destination = self
                .grid
                .index(position)
                .expect("target was clipped to the grid");
            let source = if coherent {
                self.grid
                    .index(shifted(donor, offset))
                    .expect("complete patch was checked")
            } else {
                self.donor_at(region, shifted(donor, offset))
                    .unwrap_or(matched)
            };
            let amount = if self.flags[destination] & FEATHERED != 0 {
                (self.masks.coverage)(self.masks.target, center(position))
            } else {
                1.0
            };
            let rgb = self.donor_rgb(region, source);
            for (channel, sample) in self.pixels[destination][..3].iter_mut().zip(rgb) {
                *channel = if amount == 1.0 {
                    sample
                } else {
                    let amount = f64::from(amount);
                    (f64::from(*channel) * (1.0 - amount) + f64::from(sample) * amount) as f32
                };
            }
            self.flags[destination] = if self.pixels[destination][3] > 0.0 {
                KNOWN
            } else {
                0
            };
        }
    }

    fn fallback(&self, search: &Search<'_>) -> usize {
        let pool = &self.donors[search.region];
        let mut best = (f32::INFINITY, pool.indices[0] as usize);
        for index in pool.candidates(search.anchor) {
            let point = self.grid.point(index);
            let [dx, dy] = difference(point, search.anchor);
            let distance = (dx as f32 * dx as f32 + dy as f32 * dy as f32).sqrt();
            let mut score = 0.03 * distance / (24.0 + distance);
            if let Some(guide) = &search.guide {
                score += guide.score(point);
            }
            if !search.context.is_empty() {
                score += search
                    .context
                    .iter()
                    .map(|sample| color_distance(sample.rgb, self.pixels[index]))
                    .sum::<f32>()
                    / search.context.len() as f32;
            }
            if score < best.0 {
                best = (score, index);
            }
        }
        best.1
    }

    fn donor_rgb(&self, region: Region, index: usize) -> [f32; 3] {
        let color = self.pixels[index];
        let [r, g, b, _] = color;
        if self.grain == 1.0 {
            return [r, g, b];
        }
        let point = self.grid.point(index);
        let mut sum = [0.0_f64; 3];
        let mut weight = 0.0;
        for (_, donor) in self.grid.patch(point, 1) {
            if self.is_donor(region, donor) {
                let sample = self.pixels[donor];
                // A small, edge-aware kernel attenuates fine donor grain while retaining
                // contrast on strong edges. The default copies the exact native samples.
                let w = f64::from((1.0 - color_distance(color, sample) / 0.14).max(0.0));
                weight += w;
                for channel in 0..3 {
                    sum[channel] += f64::from(sample[channel]) * w;
                }
            }
        }
        let grain = f64::from(self.grain);
        std::array::from_fn(|channel| {
            ((sum[channel] / weight) * (1.0 - grain) + f64::from(color[channel]) * grain) as f32
        })
    }
}

fn color_distance(a: [f32; 4], b: [f32; 4]) -> f32 {
    let channel = |i: usize| ((a[i] - b[i]).abs() / (1.0 + a[i].abs().max(b[i].abs()))).min(2.0);
    (channel(0) + channel(1) + channel(2)) / 3.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remove_with_coverage(
        pixels: &mut [[f32; 4]],
        width: u32,
        height: u32,
        coverage: impl Fn([f64; 2]) -> [f32; 3],
        guides: &[Vec<[f64; 2]>],
        grain: f32,
    ) -> QResult<()> {
        apply_remove(
            pixels,
            width,
            height,
            RemoveMasks {
                target: "target",
                sampling: Some("sampling"),
                protection: Some("protection"),
                regions: &[],
                coverage: &|mask, point| {
                    coverage(point)[match mask {
                        "target" => 0,
                        "sampling" => 1,
                        "protection" => 2,
                        _ => unreachable!(),
                    }]
                },
            },
            guides,
            grain,
        )
    }

    #[test]
    fn a_guide_carries_a_thin_diagonal_ridge_through_the_target() {
        let (width, height) = (100u32, 76u32);
        let grid = Grid { width, height };
        let in_target = |[x, y]: Point| (38..62).contains(&x) && (19..55).contains(&y);
        let value = |[x, y]: Point| {
            if (x - y - 12).abs() <= 1 { 0.8 } else { 0.18 }
        };
        let mut pixels: Vec<[f32; 4]> = (0..width as usize * height as usize)
            .map(|index| {
                let point = grid.point(index);
                let rgb = if in_target(point) { 0.99 } else { value(point) };
                [rgb, rgb, rgb, 1.0]
            })
            .collect();
        remove_with_coverage(
            &mut pixels,
            width,
            height,
            |[x, y]| [f32::from(in_target([x as i32, y as i32])), 1.0, 0.0],
            &[vec![[13.5, 1.5], [81.5, 69.5]]],
            1.0,
        )
        .unwrap();
        for x in 38..62 {
            assert_eq!(
                pixels[grid.index([x, x - 12]).unwrap()][0],
                0.8,
                "ridge at x={x}"
            );
            assert_eq!(
                pixels[grid.index([x, x - 8]).unwrap()][0],
                0.18,
                "background at x={x}"
            );
        }
    }

    #[test]
    fn sampling_and_protection_apply_to_every_source_read_and_target_write() {
        let original = [
            [0.74, 0.8, 0.9, 0.35],  // feathered target
            [0.51, 0.6, 0.7, 0.2],   // protected target
            [1.0, 1.0, 1.0, 1.0],    // protected donor
            [0.8, 0.8, 0.8, 0.0],    // transparent donor
            [0.64, 0.64, 0.64, 1.0], // outside sampling mask
            [0.25, 0.25, 0.25, 1.0], // only allowed donor
        ];
        for grain in [0.0, 1.0] {
            let mut pixels = original;
            remove_with_coverage(
                &mut pixels,
                6,
                1,
                |[x, _]| match x as usize {
                    0 => [0.5, 1.0, 0.0],
                    1 => [1.0, 1.0, 0.01],
                    2 => [0.0, 1.0, 0.01],
                    4 => [0.0, 0.0, 0.0],
                    _ => [0.0, 1.0, 0.0],
                },
                &[],
                grain,
            )
            .unwrap();
            assert_eq!(
                pixels[0],
                [
                    0.74 * 0.5 + 0.125,
                    0.8 * 0.5 + 0.125,
                    0.9 * 0.5 + 0.125,
                    0.35
                ]
            );
            assert_eq!(pixels[1..], original[1..]);
        }
    }

    #[test]
    fn default_grain_transfers_exact_donor_variation() {
        let grid = Grid {
            width: 64,
            height: 53,
        };
        let original: Vec<[f32; 4]> = (0..64 * 53)
            .map(|index| {
                let [x, y] = grid.point(index);
                let value = if (x + y) % 2 == 0 { 0.45 } else { 0.55 };
                [value, value, value, 1.0]
            })
            .collect();
        let coverage = |[x, y]: [f64; 2]| {
            [
                f32::from((22.0..43.0).contains(&x) && (16.0..38.0).contains(&y)),
                1.0,
                0.0,
            ]
        };
        let mut texture = original.clone();
        let mut smooth = original.clone();
        remove_with_coverage(&mut texture, grid.width, grid.height, coverage, &[], 1.0).unwrap();
        remove_with_coverage(&mut smooth, grid.width, grid.height, coverage, &[], 0.0).unwrap();
        let mut exact = 0;
        for (index, (&actual, (&expected, &low_grain))) in
            texture.iter().zip(original.iter().zip(&smooth)).enumerate()
        {
            if coverage(center(grid.point(index)))[0] > 0.0 {
                assert!([0.45, 0.55].contains(&actual[0]));
                assert!((low_grain[0] - 0.5).abs() < (actual[0] - 0.5).abs());
                exact += usize::from(actual == expected);
            } else {
                assert_eq!(actual, expected);
                assert_eq!(low_grain, expected);
            }
        }
        assert!(
            exact > 420,
            "checkerboard phase preserved for {exact}/462 pixels"
        );
    }

    #[test]
    fn no_target_is_a_noop_and_no_donors_is_an_error_before_writes() {
        let original = [[0.23, 0.12, 0.75, 0.3]];
        let mut pixels = original;
        remove_with_coverage(&mut pixels, 1, 1, |_| [1.0, 0.0, 1.0], &[], 1.0).unwrap();
        assert_eq!(pixels, original);
        let error =
            remove_with_coverage(&mut pixels, 1, 1, |_| [1.0, 1.0, 0.0], &[], 1.0).unwrap_err();
        assert_eq!(error.code, "remove_no_donors");
        assert_eq!(pixels, original);
    }

    #[test]
    fn a_one_pixel_wide_image_can_transfer_a_coherent_patch() {
        let original = [
            [0.1, 0.12, 0.14, 1.0],
            [0.2, 0.23, 0.26, 1.0],
            [0.3, 0.34, 0.38, 1.0],
        ];
        let mut pixels = [[0.0, 0.0, 0.0, 1.0]; 6];
        pixels[..3].copy_from_slice(&original);
        remove_with_coverage(
            &mut pixels,
            1,
            6,
            |[_, y]| [f32::from(y >= 3.0), 1.0, 0.0],
            &[],
            1.0,
        )
        .unwrap();
        assert_eq!(pixels[3..], original);
    }
}
