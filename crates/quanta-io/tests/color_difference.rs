//! Perceptual acceptance for the pinned, relative-colorimetric Little CMS chart.
use quanta_io::{DecodedPixels, decode};
use serde_json::Value;
use std::fs;
use std::path::Path;

// IEC sRGB and Bradford-adapted D50 CIE 1931 2° Lab, as used by the ICC connection space.
fn lab(rgb: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = rgb.map(|v| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let xyz = [
        (0.4360747 * r + 0.3850649 * g + 0.1430804 * b) / 0.96422,
        0.2225045 * r + 0.7168786 * g + 0.0606169 * b,
        (0.0139322 * r + 0.0971045 * g + 0.7141733 * b) / 0.82521,
    ];
    let [x, y, z] = xyz.map(|v| {
        if v > 216. / 24389. {
            v.cbrt()
        } else {
            (24389. / 27. * v + 16.) / 116.
        }
    });
    [116. * y - 16., 500. * (x - y), 200. * (y - z)]
}

// CIEDE2000 with all three parametric weighting factors set to one.
fn delta_e_00([l1, a1, b1]: [f64; 3], [l2, a2, b2]: [f64; 3]) -> f64 {
    let ratio = |c: f64| c.powi(7) / (c.powi(7) + 25f64.powi(7));
    let g = 0.5 * (1. - ratio((a1.hypot(b1) + a2.hypot(b2)) / 2.).sqrt());
    let (ap1, ap2) = ((1. + g) * a1, (1. + g) * a2);
    let (c1, c2) = (ap1.hypot(b1), ap2.hypot(b2));
    let (h1, h2) = (
        b1.atan2(ap1).to_degrees().rem_euclid(360.),
        b2.atan2(ap2).to_degrees().rem_euclid(360.),
    );
    let mut dh = h2 - h1;
    if c1 * c2 == 0. {
        dh = 0.;
    } else if dh > 180. {
        dh -= 360.;
    } else if dh < -180. {
        dh += 360.;
    }
    let hbar = if c1 * c2 == 0. {
        h1 + h2
    } else if (h1 - h2).abs() <= 180. {
        (h1 + h2) / 2.
    } else if h1 + h2 < 360. {
        (h1 + h2 + 360.) / 2.
    } else {
        (h1 + h2 - 360.) / 2.
    };
    let cos = |angle: f64| angle.to_radians().cos();
    let t = 1. - 0.17 * cos(hbar - 30.) + 0.24 * cos(2. * hbar) + 0.32 * cos(3. * hbar + 6.)
        - 0.20 * cos(4. * hbar - 63.);
    let lc = ((l1 + l2) / 2. - 50.).powi(2);
    let cb = (c1 + c2) / 2.;
    let dl = (l2 - l1) / (1. + 0.015 * lc / (20. + lc).sqrt());
    let dc = (c2 - c1) / (1. + 0.045 * cb);
    let d_h = 2. * (c1 * c2).sqrt() * (dh / 2.).to_radians().sin() / (1. + 0.015 * cb * t);
    let rt = -2.
        * ratio(cb).sqrt()
        * (60. * (-((hbar - 275.) / 25.).powi(2)).exp())
            .to_radians()
            .sin();
    (dl * dl + dc * dc + d_h * d_h + rt * dc * d_h).sqrt()
}

#[test]
fn published_sharma_wu_dalal_reference_pairs() {
    // Published supplemental test data, https://hajim.rochester.edu/ece/sites/gsharma/ciede2000/
    for (a, b, expected) in [
        ([50., 2.6772, -79.7751], [50., 0., -82.7485], 2.0425),
        ([50., 3.1571, -77.2803], [50., 0., -82.7485], 2.8615),
        ([50., 0., 0.], [50., -1., 2.], 2.3669),
        ([50., 2.5, 0.], [50., 0., -2.5], 4.3065),
        ([50., 2.49, -0.001], [50., -2.49, 0.0009], 7.1792),
        ([50., 2.49, -0.001], [50., -2.49, 0.0011], 7.2195),
        ([50., -0.001, 2.49], [50., 0.0011, -2.49], 4.7461),
        (
            [60.2574, -34.0099, 36.2677],
            [60.4626, -34.1751, 39.4387],
            1.2644,
        ),
    ] {
        assert!((delta_e_00(a, b) - expected).abs() < 0.0001);
        assert!((delta_e_00(b, a) - expected).abs() < 0.0001);
    }
}

#[test]
fn decoded_icc_patches_match_pinned_little_cms_within_declared_delta_e() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/icc");
    let oracle: Value = serde_json::from_slice(&fs::read(root.join("de00.json")).unwrap()).unwrap();
    let source = fs::read(root.join(oracle["file"].as_str().unwrap())).unwrap();
    assert_eq!(quanta_core::sha256(&source), oracle["source_sha256"]);
    let image = decode(&source, None, None).unwrap();
    assert_eq!(
        image.info.icc_digest.unwrap(),
        oracle["source_profile_sha256"]
    );
    let DecodedPixels::Raster(pixels) = image.pixels else {
        panic!("expected RGB")
    };
    let reference = oracle["expected_lab"].as_array().unwrap();
    let tolerance = oracle["max_delta_e00"].as_f64().unwrap();
    assert_eq!(pixels.len(), reference.len());
    for (index, (actual, reference)) in pixels.iter().zip(reference).enumerate() {
        let actual = lab(std::array::from_fn(|i| f64::from(actual[i])));
        let reference = std::array::from_fn(|i| reference[i].as_f64().unwrap());
        let distance = delta_e_00(actual, reference);
        assert!(
            distance <= tolerance,
            "patch {index} ΔE00 {distance} exceeds {tolerance}"
        );
    }
}
