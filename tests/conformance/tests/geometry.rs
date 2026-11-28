mod common;

use std::fs;

use common::{ProcessEnvironment, Transport, fixture, sha256};
use quanta_core::{Frame, GeometryMap};
use quanta_service::Command;
use serde_json::{Value, json};

const LINEAR: &str = "scene-linear-srgb-v1";
const PROFILE: &str = "canon-efs-17-55-17-f28-10m-v1";
const LENS_OPERATIONS: [&str; 3] = [
    "lens_distortion",
    "lens_vignette",
    "lens_chromatic_aberration",
];

fn cases() -> Value {
    serde_json::from_slice(&fs::read(fixture("geometry/cases.json")).unwrap()).unwrap()
}

fn revision(reply: &Value) -> &str {
    reply["revision"]["id"].as_str().unwrap()
}

fn node(id: &str, kind: &str, version: u32, params: Value) -> Value {
    json!({"action": "insert", "node": {"id": id, "type": kind, "version": version, "params": params}})
}

fn rgba(rendered: &Value) -> Vec<u8> {
    let artifact = &rendered["pixels"];
    assert_eq!(artifact["format"], "rgba-f32-le");
    let bytes = fs::read(artifact["path"].as_str().unwrap()).unwrap();
    assert_eq!(sha256(&bytes), rendered["pixel_digest"]);
    bytes
}

fn sample(bytes: &[u8], width: usize, x: usize, y: usize) -> [f32; 4] {
    let offset = (y * width + x) * 16;
    std::array::from_fn(|channel| {
        f32::from_le_bytes(
            bytes[offset + 4 * channel..offset + 4 * channel + 4]
                .try_into()
                .unwrap(),
        )
    })
}

fn point(value: &Value) -> [f64; 2] {
    serde_json::from_value(value.clone()).unwrap()
}

fn near(actual: f64, expected: f64, tolerance: f64, context: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{context}: actual {actual}, expected {expected} ± {tolerance}"
    );
}

#[tokio::test]
async fn canon_lens_chart_matches_pinned_lensfun_coordinates_and_values() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("lens.quanta");
    let transport = Transport::Cli;
    let env = ProcessEnvironment::default();
    let reference = cases();
    let opened = transport
        .call(
            Command::Open,
            json!({"document": document, "source": fixture("geometry/chart-1.png"), "interpretation": LINEAR}),
            &env,
        )
        .await
        .success();
    assert_eq!(
        opened["source"]["identity"]["digest"],
        reference["assets"][0]["sha256"]
    );
    assert_eq!(
        opened["source"]["identity"]["interpretation"]["domain"],
        "scene_linear"
    );
    let profile = opened["lens_calibrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|profile| profile["id"] == PROFILE)
        .unwrap();
    assert_eq!(profile["digest"], reference["calibration"]["sha256"]);
    assert_eq!(profile["license"], "CC-BY-SA-3.0");
    let baseline = revision(&opened);
    let native = transport
        .call(
            Command::Render,
            json!({"document": document, "revision": baseline, "profile": "working"}),
            &env,
        )
        .await
        .success();
    let baseline_bytes = rgba(&native);
    let width = native["frame"]["width"].as_u64().unwrap() as usize;
    for (kind, entry) in
        LENS_OPERATIONS
            .into_iter()
            .zip([Transport::Cli, Transport::Mcp, Transport::Service])
    {
        let candidate = entry
            .call(
                Command::Apply,
                json!({
                    "document": document, "base_revision": baseline,
                    "edits": [node("correction", kind, 1, json!({"profile": PROFILE}))],
                }),
                &env,
            )
            .await
            .success();
        assert!(
            candidate["revision"]["recipe"]["dependencies"]
                .as_array()
                .unwrap()
                .contains(&profile["digest"])
        );
        let output = entry.call(Command::Render, json!({"document": document, "revision": revision(&candidate), "profile": "working"}), &env).await.success();
        assert_eq!(
            output["settings"]["lens_calibrations"],
            json!([profile["digest"]])
        );
        let output_bytes = rgba(&output);
        let lens_map = output["frame"]
            .get("geometry")
            .map(|map| serde_json::from_value::<GeometryMap>(map.clone()).unwrap());
        assert_eq!(lens_map.is_some(), kind == "lens_distortion");
        for test in reference["lens_expected"].as_array().unwrap() {
            let [x, y] = point(&test["point"]).map(|x| x as usize);
            let unchanged = sample(&baseline_bytes, width, x, y);
            let corrected = sample(&output_bytes, width, x, y);
            for channel in 0..3 {
                near(
                    f64::from(unchanged[channel]),
                    test["baseline"][channel].as_f64().unwrap(),
                    1e-7,
                    "chart decode",
                );
                near(
                    f64::from(corrected[channel]),
                    test[kind][channel].as_f64().unwrap(),
                    reference["comparison"]["lens_sample_max_abs"]
                        .as_f64()
                        .unwrap(),
                    kind,
                );
            }
            if let Some(map) = &lens_map {
                let mapped = map.to_source([x as f64 + 0.5, y as f64 + 0.5]).unwrap();
                for (actual, expected) in mapped
                    .into_iter()
                    .zip(point(&test["distortion_source_center"]))
                {
                    near(
                        actual,
                        expected,
                        reference["comparison"]["coordinate_max_abs_px"]
                            .as_f64()
                            .unwrap(),
                        "Lensfun input position",
                    );
                }
            }
        }
        let neutral = entry
            .call(
                Command::Apply,
                json!({
                    "document": document, "base_revision": baseline,
                    "edits": [node("neutral", kind, 1, json!({"profile": PROFILE, "strength": 0}))],
                }),
                &env,
            )
            .await
            .success();
        let neutral = entry
            .call(
                Command::Render,
                json!({"document": document, "revision": revision(&neutral), "profile": "working"}),
                &env,
            )
            .await
            .success();
        assert_eq!(neutral["pixel_digest"], native["pixel_digest"]);
    }
}

#[tokio::test]
async fn nonlinear_frames_keep_feathered_masks_anchored_through_all_exif_orientations() {
    let temp = tempfile::tempdir().unwrap();
    let env = ProcessEnvironment::default();
    let reference = cases();
    let source_marker = point(&reference["source_marker_center"]);
    let corners: Vec<_> = reference["corners"]
        .as_array()
        .unwrap()
        .iter()
        .map(point)
        .collect();
    for (index, (placement, asset)) in reference["placement_expected"]
        .as_array()
        .unwrap()
        .iter()
        .zip(reference["assets"].as_array().unwrap())
        .enumerate()
    {
        let transport = if index % 2 == 0 {
            Transport::Cli
        } else {
            Transport::Mcp
        };
        let document = temp.path().join(format!("orientation-{index}.quanta"));
        let opened = transport
            .call(
                Command::Open,
                json!({"document": document,
            "source": fixture(&format!("geometry/{}", asset["path"].as_str().unwrap())), "interpretation": LINEAR}),
                &env,
            )
            .await
            .success();
        assert_eq!(opened["source"]["identity"]["digest"], asset["sha256"]);
        assert_eq!(
            opened["source"]["identity"]["interpretation"]["orientation"],
            placement["orientation"]
        );
        let base = revision(&opened);
        let crop: [u32; 4] = serde_json::from_value(placement["crop"].clone()).unwrap();
        let edited = transport.call(Command::Apply, json!({"document": document, "base_revision": base, "edits": [
            node("lens", "lens_distortion", 1, json!({"profile": PROFILE})),
            node("rectify", "perspective", 1, json!({
                "top_left_x": corners[0][0], "top_left_y": corners[0][1], "top_right_x": corners[1][0], "top_right_y": corners[1][1],
                "bottom_right_x": corners[2][0], "bottom_right_y": corners[2][1], "bottom_left_x": corners[3][0], "bottom_left_y": corners[3][1],
            })),
            node("crop", "crop", 1, json!({"x": crop[0], "y": crop[1], "width": crop[2], "height": crop[3]})),
        ]}), &env).await.success();
        let preview = transport
            .call(
                Command::Render,
                json!({"document": document, "revision": revision(&edited),
            "long_edge": reference["long_edge"]}),
                &env,
            )
            .await
            .success();
        let frame: Frame = serde_json::from_value(preview["frame"].clone()).unwrap();
        assert!(frame.source_to_frame.is_none());
        assert_eq!(
            json!([frame.width, frame.height]),
            placement["preview_size"]
        );
        let map = frame.geometry.as_ref().unwrap();
        assert!(map.is_valid(Some([frame.width, frame.height])));
        let expected = point(&placement["marker_preview_center"]);
        let actual = map.from_source(source_marker).unwrap();
        for (actual, expected) in actual.into_iter().zip(expected) {
            near(
                actual,
                expected,
                reference["comparison"]["coordinate_max_abs_px"]
                    .as_f64()
                    .unwrap(),
                "source-marker forward mapping",
            );
        }
        for (actual, expected) in map
            .to_source(actual)
            .unwrap()
            .into_iter()
            .zip(source_marker)
        {
            near(actual, expected, 1e-8, "source-marker round trip");
        }
        let mask = transport.call(Command::Mask, json!({"document": document, "frame": frame.id, "geometry": {
            "type": "brush", "points": [expected], "radius": placement["radius_frame_pixels"], "feather": placement["feather_frame_pixels"],
        }}), &env).await.success();
        assert_eq!(mask["mask"]["geometry"], preview["frame"]["geometry"]);
        let new_branch = transport
            .call(
                Command::Apply,
                json!({"document": document,
                    "base_revision": base, "edits": [node("branch-crop", "crop", 1,
                        json!({"x": 3, "y": 4, "width": crop[2], "height": crop[3]}))],
                }),
                &env,
            )
            .await
            .success();
        // Each public call starts a fresh process, so the warped mask has been read from disk.
        let coverage = transport
            .call(
                Command::Render,
                json!({"document": document, "revision": revision(&new_branch),
            "coverage": mask["mask"]["id"]}),
                &env,
            )
            .await
            .success();
        let bytes = rgba(&coverage);
        for coverage_check in placement["coverage_checks"].as_array().unwrap() {
            let [x, y] = point(&coverage_check["observed_pixel_center"]).map(|x| x as usize);
            let actual = sample(&bytes, crop[2] as usize, x - 3, y - 4)[0];
            near(
                f64::from(actual),
                coverage_check["coverage"].as_f64().unwrap(),
                reference["comparison"]["coverage_max_abs"]
                    .as_f64()
                    .unwrap(),
                "feathered brush stays at calibrated marker",
            );
        }
        if index == 0 {
            let exact = transport.call(Command::Render, json!({"document": document, "revision": revision(&edited),
                "long_edge": reference["long_edge"], "region": {"x": 15, "y": 8, "width": 17, "height": 11}}), &env).await.success();
            let full_bytes = rgba(&preview);
            let check: Vec<_> = full_bytes
                .chunks_exact(frame.width as usize * 16)
                .skip(8)
                .take(11)
                .flat_map(|row| row[15 * 16..32 * 16].iter().copied())
                .collect();
            assert_eq!(rgba(&exact), check);
            let comparison = transport.call(Command::Compare, json!({"document": document, "revision": base,
                "other_revision": revision(&edited), "frame": frame.id, "long_edge": reference["long_edge"], "mode": "statistics"}), &env).await.success();
            assert_eq!(
                comparison["comparison"]["alignment"],
                "explicit-common-frame"
            );
            assert!(comparison["comparison"]["weight"].as_f64().unwrap() > 2000.0);
        }
    }
}

#[tokio::test]
async fn arbitrary_rotation_and_straighten_pin_transparent_canvas_and_reject_ambiguous_points() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("rotate.quanta");
    let env = ProcessEnvironment::default();
    let transport = Transport::Mcp;
    let opened = transport
        .call(
            Command::Open,
            json!({"document": document,
        "source": fixture("geometry/chart-1.png"), "interpretation": LINEAR}),
            &env,
        )
        .await
        .success();
    let base = revision(&opened);
    for (kind, version, width, height) in [("rotate", 2, 114, 114), ("straighten", 1, 96, 64)] {
        let candidate = transport
            .call(
                Command::Apply,
                json!({"document": document, "base_revision": base,
            "edits": [node("rotate", kind, version, json!({"degrees": 45}))]}),
                &env,
            )
            .await
            .success();
        let rendered = transport
            .call(
                Command::Render,
                json!({"document": document, "revision": revision(&candidate)}),
                &env,
            )
            .await
            .success();
        assert_eq!(rendered["frame"]["width"], width);
        assert_eq!(rendered["frame"]["height"], height);
        assert_eq!(sample(&rgba(&rendered), width as usize, 0, 0), [0.0; 4]);
        let frame: Frame = serde_json::from_value(rendered["frame"].clone()).unwrap();
        let center = frame
            .geometry
            .as_ref()
            .unwrap()
            .from_source([48.0, 32.0])
            .unwrap();
        near(center[0], width as f64 / 2.0, 1e-10, "rotation center x");
        near(center[1], height as f64 / 2.0, 1e-10, "rotation center y");
        let error = transport
            .call(
                Command::Mask,
                json!({"document": document, "frame": frame.id,
            "geometry": {"type": "brush", "points": [[0.5, 0.5]], "radius": 1.0}}),
                &env,
            )
            .await;
        assert!(error.error);
        assert_eq!(error.body["error"]["code"], "frame_mismatch");
        assert_eq!(error.body["error"]["details"]["frame"], frame.id);
    }
    let before = transport
        .call(Command::Describe, json!({"document": document}), &env)
        .await
        .success();
    let rejected = transport.call(Command::Apply, json!({"document": document, "base_revision": base, "edits": [
        node("valid-exposure", "exposure", 1, json!({"ev": 1.0})),
        node("singular-perspective", "perspective", 1, json!({"top_left_x": 1.0, "top_left_y": 1.0})),
    ]}), &env).await;
    assert!(rejected.error);
    assert_eq!(rejected.body["error"]["code"], "invalid_parameter");
    assert_eq!(rejected.body["error"]["node_id"], "singular-perspective");
    let after = transport
        .call(Command::Describe, json!({"document": document}), &env)
        .await
        .success();
    assert_eq!(before["revisions"], after["revisions"]);
}
