use quanta_core::{Node, QResult};

use crate::{
    adjust::{blend, linear_srgb_luminance},
    number,
};

/// Four independent uniform variates from the SplitMix64 finalizer approximate a
/// normal variate without relying on a platform RNG or an iteration order.
fn lattice(seed: u64, x: i64, y: i64) -> f64 {
    let mut bits = seed
        ^ (x as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (y as u64).wrapping_mul(0xd6e8_feb8_6659_fd93);
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    bits ^= bits >> 31;
    let sum = (bits as u16) as u32
        + ((bits >> 16) as u16) as u32
        + ((bits >> 32) as u16) as u32
        + (bits >> 48) as u32;
    (f64::from(sum) - 131070.0) * (1.7320508075688772 / 65536.0)
}

fn field(seed: u64, x: f64, y: f64) -> f64 {
    let (ix, iy) = (libm::floor(x) as i64, libm::floor(y) as i64);
    let smooth = |v: f64| v * v * (3.0 - 2.0 * v);
    let (u, v) = (smooth(x - ix as f64), smooth(y - iy as f64));
    let a = lattice(seed, ix, iy) * (1.0 - u) + lattice(seed, ix + 1, iy) * u;
    let b = lattice(seed, ix, iy + 1) * (1.0 - u) + lattice(seed, ix + 1, iy + 1) * u;
    // Preserve variance between lattice sites. Otherwise coarse grain visibly
    // alternates between smooth and noisy patches.
    let energy = ((1.0 - u).powi(2) + u * u) * ((1.0 - v).powi(2) + v * v);
    (a * (1.0 - v) + b * v) / libm::sqrt(energy)
}

pub(crate) fn apply(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let strength = number(node, "strength")?;
    if strength == 0.0 {
        return Ok(());
    }
    let size = number(node, "size")?;
    let seed = number(node, "seed")? as u64 ^ 0x243f_6a88_85a3_08d3;
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let weight = coverage(index);
        if weight == 0.0 || pixel[3] == 0.0 {
            continue;
        }
        let input = [pixel[0], pixel[1], pixel[2]].map(f64::from);
        let luminance = linear_srgb_luminance(input).max(0.0);
        let (x, y) = (
            (index % width as usize) as f64,
            (index / width as usize) as f64,
        );
        let noise = if size == 1.0 {
            lattice(seed, x as i64, y as i64)
        } else {
            // Blend independent orientations to soften the coarse lattice axes.
            // Fade the rotated layer in continuously from native pixel grain.
            let mix = 0.5 * (size - 1.0).min(1.0);
            let first = field(seed, x / size, y / size);
            let second = field(
                !seed,
                (0.8 * x - 0.6 * y) / size,
                (0.6 * x + 0.8 * y) / size,
            );
            (first * (1.0 - mix) + second * mix) / libm::sqrt((1.0 - mix).powi(2) + mix * mix)
        };
        let fluctuation = 0.08 * strength * noise * libm::sqrt(luminance);
        blend(node, pixel, input.map(|c| c + fluctuation), weight)?;
    }
    Ok(())
}
