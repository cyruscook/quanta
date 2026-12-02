# Lens calibrations

The calibration files adapt Lensfun's database at commit `37238fcef563196fb798f6151cb9023968b26c40`. Credit belongs to the Lensfun project and the contributors who measured the lenses. Each file links to its source record. The extracted data is distributed under the same [CC BY-SA 3.0 license](../../../packaging/licenses/lensfun-calibration-CC-BY-SA-3.0.txt).

The original single-point Canon EF-S calibration retains its release representation. The files under `profiles/` reorganize the pinned XML records as JSON, retaining the measured values and adding explicit neutral terms where the XML omits them. Within each array the rows have the following columns.

| Sample array | Columns |
| --- | --- |
| PTLens distortion | Focal length in mm, a, b, c |
| Poly3 distortion | Focal length in mm, 0, k1, 0 |
| Poly3 lateral chromatic aberration (`tca`) | Focal length in mm, vr, cr, br, vb, cb, bb |
| PA vignetting | Focal length in mm, f-number, focus distance in meters, k1, k2, k3 |

Quanta pins the SHA-256 of the entire JSON profile. A changed calibration uses a new profile ID.
