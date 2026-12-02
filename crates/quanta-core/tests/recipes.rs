use quanta_core::{
    Alpha, Edit, GridSpace, InputDomain, Interpretation, ParameterType, PlanStepKind, Primaries,
    Recipe, Revision, SignalConversion, SignalIntent, SourceIdentity, Stage, Transfer,
    ViewTransform, WhitePoint, operation_masks, operation_schema, operation_schema_for_renderer,
};
use serde_json::{Value, json};

fn recipe(domain: InputDomain, orientation: u8) -> Recipe {
    Recipe::new(SourceIdentity {
        digest: "original".into(),
        plane: 0,
        interpretation: Interpretation {
            domain,
            width: 80,
            height: 40,
            orientation,
            bit_depth: 8,
            profile: "srgb".into(),
            transfer: Transfer::Srgb,
            alpha: Alpha::None,
            decoder: "test".into(),
        },
    })
}

fn edit(value: Value) -> Edit {
    serde_json::from_value(value).unwrap()
}

fn removal(mask: Option<&str>, params: Value) -> Edit {
    edit(json!({
        "action": "insert",
        "node": {"id": "spot", "type": "remove", "version": 1, "mask": mask, "params": params},
    }))
}

#[test]
fn removal_uses_canonical_source_guides_and_detail_grid() {
    let base = recipe(InputDomain::DisplayReferred, 6);
    let schema = operation_schema("remove", 1).unwrap();
    assert_eq!(schema.stage, Stage::Detail);
    assert!(schema.supports_mask);
    assert!(schema.parameters.iter().any(|parameter| {
        parameter.name == "guides" && parameter.kind == ParameterType::Polylines
    }));
    let implicit = base.patch(&[removal(Some("target"), json!({}))]).unwrap();
    let explicit = base
        .patch(&[removal(
            Some("target"),
            json!({"frame": "source", "guides": [], "grain": 1, "sampling_mask": null}),
        )])
        .unwrap();
    assert_eq!(implicit, explicit);
    assert_eq!(implicit.operations[0].params["grain"], json!(1.0));

    let candidate = base
        .patch(&[removal(
            Some("target"),
            json!({
                "sampling_mask": "sample",
                "protection_mask": "protect",
                "guides": [[[-0.0, 0.5], [79, 39]]],
            }),
        )])
        .unwrap();
    let node = &candidate.operations[0];
    assert_eq!(node.params["guides"], json!([[[0.0, 0.5], [79.0, 39.0]]]));
    assert_eq!(
        operation_masks(node).collect::<Vec<_>>(),
        ["target", "sample", "protect"]
    );
    let plan = candidate.resolve_plan().unwrap();
    let step = plan
        .steps
        .iter()
        .find(|step| matches!(step.kind, PlanStepKind::Operation { .. }))
        .unwrap();
    assert_eq!(step.input, plan.working);
    assert_eq!(step.input_grid.space, GridSpace::Source);
    assert_eq!(
        step.dependencies,
        ["target".into(), "sample".into(), "protect".into()].into()
    );
}

#[test]
fn removal_v2_validates_ordered_donor_regions() {
    let base = recipe(InputDomain::DisplayReferred, 1);
    let valid = json!({"target_mask": "span", "sampling_mask": "donors"});
    let insert = |regions| {
        edit(json!({
            "action": "insert",
            "node": {"id": "spot", "type": "remove", "version": 2, "mask": "target",
                "params": {"donor_regions": regions}}
        }))
    };
    let v1_error = base
        .patch(&[removal(Some("target"), json!({"donor_regions": [valid]}))])
        .unwrap_err();
    assert_eq!(v1_error.field.as_deref(), Some("params.donor_regions"));
    for invalid in [
        json!([{"target_mask": "span"}]),
        json!([{"target_mask": "span", "sampling_mask": " "}]),
        json!([{"target_mask": "span", "sampling_mask": "donors", "frame": "source"}]),
        json!(vec![
            valid.clone();
            quanta_core::MAX_REMOVE_DONOR_REGIONS + 1
        ]),
    ] {
        let error = base.patch(&[insert(invalid)]).unwrap_err();
        assert_eq!(error.field.as_deref(), Some("params.donor_regions"));
    }
    let regions = json!([valid, {"target_mask": "second span", "sampling_mask": "donors"}]);
    let candidate = base.patch(&[insert(regions.clone())]).unwrap();
    let node = &candidate.operations[0];
    assert_eq!(node.params["donor_regions"], regions);
    assert_eq!(
        operation_masks(node).collect::<Vec<_>>(),
        ["target", "span", "donors", "second span", "donors"]
    );
}

#[test]
fn removal_rejects_invalid_masks_guides_and_grain() {
    let base = recipe(InputDomain::DisplayReferred, 1);
    for (mask, params, field) in [
        (None, json!({}), "mask"),
        (Some(" "), json!({}), "mask"),
        (
            Some("target"),
            json!({"sampling_mask": " "}),
            "params.sampling_mask",
        ),
        (
            Some("target"),
            json!({"protection_mask": 5}),
            "params.protection_mask",
        ),
        (Some("target"), json!({"frame": "observed"}), "params.frame"),
        (Some("target"), json!({"grain": 1.01}), "params.grain"),
        (
            Some("target"),
            json!({"guides": [[[-1, 5], [2, 3]]]}),
            "params.guides",
        ),
        (
            Some("target"),
            json!({"guides": [[[1, "2"], [2, 3]]]}),
            "params.guides",
        ),
        (
            Some("target"),
            json!({"guides": [[[1, 5], [80, 3]]]}),
            "params.guides",
        ),
        (
            Some("target"),
            json!({"guides": [[[1, 5]]]}),
            "params.guides",
        ),
        (
            Some("target"),
            json!({"guides": vec![vec![[1, 2]; 2]; 17]}),
            "params.guides",
        ),
        (
            Some("target"),
            json!({"guides": vec![vec![[1, 2]; 65]; 1]}),
            "params.guides",
        ),
        (
            Some("target"),
            json!({"guides": vec![vec![[1, 2]; 64]; 5]}),
            "params.guides",
        ),
    ] {
        let error = base.patch(&[removal(mask, params)]).unwrap_err();
        assert_eq!(error.code, "invalid_parameter");
        assert_eq!(error.field.as_deref(), Some(field));
        assert_eq!(error.node_id.as_deref(), Some("spot"));
    }
}

#[test]
fn recipe_identity_normalizes_defaults_but_keeps_edit_history() {
    let base = recipe(InputDomain::DisplayReferred, 1);
    let implicit = base
        .patch(&[edit(json!({
            "action": "insert", "node": {"id": "light-a", "type": "exposure", "version": 1}
        }))])
        .unwrap();
    let explicit = base
        .patch(&[edit(json!({
            "action": "insert",
            "node": {"id": "light-b", "type": "exposure", "version": 1, "params": {"ev": -0.0}}
        }))])
        .unwrap();

    assert_eq!(implicit.operations[0].params["ev"], json!(0.0));
    assert_eq!(implicit.digest(), explicit.digest());
    assert_ne!(
        Revision::new(Some("r0".into()), implicit.clone()).id,
        Revision::new(Some("r0".into()), explicit).id
    );
    assert_ne!(
        Revision::new(Some("r0".into()), implicit.clone()).id,
        Revision::new(Some("other-base".into()), implicit).id
    );
}

#[test]
fn placement_uses_same_stage_and_checks_crop_after_orientation() {
    let base = recipe(InputDomain::DisplayReferred, 6);
    let candidate = base
        .patch(&[
            edit(json!({
                "action": "insert",
                "node": {"id": "rotate", "type": "rotate", "version": 1, "params": {"degrees": 90}}
            })),
            edit(json!({
                "action": "insert",
                "node": {"id": "crop", "type": "crop", "version": 1, "params": {"width": 60, "height": 40}}
            })),
            edit(json!({
                "action": "insert",
                "node": {"id": "exposure", "type": "exposure", "version": 1, "params": {"ev": 0.35}}
            })),
        ])
        .unwrap();
    let order: Vec<_> = candidate
        .operations
        .iter()
        .map(|node| node.id.as_str())
        .collect();
    assert_eq!(order, ["exposure", "rotate", "crop"]);

    let error = candidate
        .patch(&[edit(json!({"action": "move", "node_id": "crop"}))])
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("params.width"));
    assert_eq!(error.node_id.as_deref(), Some("crop"));

    let error = candidate
        .patch(&[edit(
            json!({"action": "move", "node_id": "crop", "after": "exposure"}),
        )])
        .unwrap_err();
    assert_eq!(error.code, "invalid_order");
    assert_eq!(error.field.as_deref(), Some("after"));
}

#[test]
fn operations_report_unsupported_domain_or_unknown_parameter() {
    let base = recipe(InputDomain::DisplayReferred, 1);
    let error = base
        .patch(&[edit(json!({
            "action": "insert", "node": {"id": "wb", "type": "white_balance", "version": 1}
        }))])
        .unwrap_err();
    assert_eq!(error.code, "unsupported_operation");
    assert_eq!(error.field.as_deref(), Some("type"));
    assert_eq!(error.node_id.as_deref(), Some("wb"));

    let error = base
        .patch(&[edit(json!({
            "action": "insert",
            "node": {"id": "light", "type": "exposure", "version": 1, "params": {"gain": 2}}
        }))])
        .unwrap_err();
    assert_eq!(error.code, "invalid_parameter");
    assert_eq!(error.field.as_deref(), Some("params.gain"));
    assert_eq!(error.node_id.as_deref(), Some("light"));
}

#[test]
fn resolves_display_light_operations_and_geometry_in_plan_order() {
    let base = recipe(InputDomain::DisplayReferred, 6);
    let candidate = base
        .patch(&[
            edit(json!({
                "action": "insert",
                "node": {"id": "light", "type": "exposure", "version": 1, "mask": "retained-mask"}
            })),
            edit(json!({
                "action": "insert",
                "node": {"id": "crop", "type": "crop", "version": 1,
                         "params": {"width": 20, "height": 30}}
            })),
            edit(json!({
                "action": "insert",
                "node": {"id": "finish", "type": "sharpen", "version": 1}
            })),
        ])
        .unwrap();
    let plan = candidate.resolve_plan().unwrap();
    assert_eq!(plan.source.transfer, Transfer::Srgb);
    assert_eq!(plan.working.transfer, Transfer::Linear);
    assert_eq!(plan.working.intent, SignalIntent::Display);
    assert_eq!(plan.working.primaries, Some(Primaries::Srgb));
    assert_eq!(plan.working.white_point, Some(WhitePoint::D65));
    assert_eq!(plan.output.transfer, Transfer::Srgb);
    assert_eq!(plan.view, ViewTransform::Srgb);

    let [raster, decode, light, orient, crop, view, sharpen, encode] = plan.steps.as_slice() else {
        panic!("unexpected step list: {:?}", plan.steps);
    };
    assert!(matches!(
        raster.kind,
        PlanStepKind::Conversion {
            conversion: SignalConversion::RasterToWorking
        }
    ));
    assert!(matches!(
        decode.kind,
        PlanStepKind::Conversion {
            conversion: SignalConversion::SrgbDecode
        }
    ));
    assert!(matches!(
        &light.kind,
        PlanStepKind::Operation { node, .. } if node.params["ev"] == json!(0.0)
    ));
    assert!(light.dependencies.contains("retained-mask"));
    assert_eq!(light.input_grid.space, GridSpace::Source);
    assert!(matches!(
        orient.kind,
        PlanStepKind::Orient { orientation: 6 }
    ));
    assert_eq!(orient.output_grid.space, GridSpace::Canvas);
    assert_eq!((crop.input_grid.width, crop.input_grid.height), (40, 80));
    assert_eq!((crop.output_grid.width, crop.output_grid.height), (20, 30));
    assert!(matches!(
        view.kind,
        PlanStepKind::View {
            transform: ViewTransform::Srgb
        }
    ));
    assert_eq!(sharpen.input.transfer, Transfer::Linear);
    assert!(matches!(
        encode.kind,
        PlanStepKind::Conversion {
            conversion: SignalConversion::SrgbEncode
        }
    ));
    for pair in plan.steps.windows(2) {
        assert_eq!(pair[0].output, pair[1].input);
        assert_eq!(pair[0].output_grid, pair[1].input_grid);
    }
}

#[test]
fn raw_plan_keeps_sensor_operations_before_calibration_and_view() {
    let mut base = recipe(InputDomain::Raw, 1);
    base.source.interpretation.transfer = Transfer::Linear;
    base.source.interpretation.profile = "camera-v1:camera-calibration-digest".into();
    base.dependencies.insert("camera-calibration-digest".into());
    let candidate = base
        .patch(&[edit(json!({
            "action": "insert",
            "node": {"id": "balance", "type": "white_balance", "version": 1}
        }))])
        .unwrap();
    let plan = candidate.resolve_plan().unwrap();
    assert_eq!(plan.source.intent, SignalIntent::Sensor);
    assert_eq!(plan.source.primaries, None);
    assert_eq!(plan.working.intent, SignalIntent::Scene);
    assert_eq!(plan.output.intent, SignalIntent::Display);
    assert_eq!(plan.view.as_str(), "raw-sdr-v1");
    let [sensor, balance, camera, _, view, _] = plan.steps.as_slice() else {
        panic!("unexpected step list: {:?}", plan.steps);
    };
    assert!(matches!(
        sensor.kind,
        PlanStepKind::Conversion {
            conversion: SignalConversion::SensorToCamera
        }
    ));
    assert!(matches!(&balance.kind, PlanStepKind::Operation { node, .. } if node.id == "balance"));
    assert_eq!(balance.input.intent, SignalIntent::Sensor);
    assert!(matches!(
        camera.kind,
        PlanStepKind::Conversion {
            conversion: SignalConversion::CameraToWorking
        }
    ));
    assert_eq!(camera.output, plan.working);
    assert!(camera.dependencies.contains("camera-calibration-digest"));
    assert_eq!(view.input, plan.working);
    assert_eq!(view.output.transfer, Transfer::Linear);
}

#[test]
fn unsupported_renderers_cannot_execute_or_change_recipes() {
    let mut base = recipe(InputDomain::DisplayReferred, 1);
    base.renderer_version = "1.0.0".into();
    assert_eq!(
        base.resolve_plan().unwrap_err().code,
        "renderer_unavailable"
    );
    assert_eq!(base.patch(&[]).unwrap_err().code, "renderer_unavailable");
}

#[test]
fn operation_discovery_declares_renderer_specific_signal_constraints() {
    let raw_balance = operation_schema("white_balance", 1).unwrap();
    let [balance] = raw_balance.signal_contracts.as_slice() else {
        panic!("white balance requires one source domain");
    };
    assert_eq!(balance.source_domain, InputDomain::Raw);
    assert_eq!(balance.input.intent, SignalIntent::Sensor);
    assert_eq!(balance.input, balance.output);

    for kind in [
        "rgb_matrix",
        "hue_grade",
        "luminance_curve",
        "rgb_curves",
        "selective_color",
    ] {
        let schema = operation_schema(kind, 1).unwrap();
        assert!(schema.supports_mask);
        assert_eq!(schema.signal_contracts.len(), 3);
        for contract in schema.signal_contracts {
            assert_eq!(contract.input.transfer, Transfer::Linear);
            assert_eq!(contract.input.primaries, Some(Primaries::Srgb));
            assert_eq!(contract.input.white_point, Some(WhitePoint::D65));
            assert_eq!(contract.input, contract.output);
            assert_eq!(contract.grid, GridSpace::Source);
        }
    }
    assert_eq!(
        operation_schema("luminance_curve", 1).unwrap().parameters,
        operation_schema("tone_curve", 1).unwrap().parameters
    );

    let sharpen = operation_schema("sharpen", 1).unwrap();
    for contract in sharpen.signal_contracts {
        assert_eq!(contract.input.intent, SignalIntent::Display);
        assert_eq!(contract.input.transfer, Transfer::Linear);
        assert_eq!(contract.grid, GridSpace::Canvas);
    }
    assert_eq!(
        operation_schema_for_renderer("exposure", 1, "1.0.0")
            .unwrap_err()
            .code,
        "renderer_unavailable"
    );
}

#[test]
fn channel_curves_and_color_anchors_validate_and_canonicalize() {
    let base = recipe(InputDomain::SceneLinear, 1);
    let patch = |kind, params: Value| {
        base.patch(&[edit(json!({
            "action": "insert",
            "node": {"id": "color", "type": kind, "version": 1, "params": params}
        }))])
    };
    let curve = patch("rgb_curves", json!({"red": [[0,0], [0.5,0.75], [1,1]]})).unwrap();
    assert_eq!(
        curve.operations[0].params["green"],
        json!([[0.0, 0.0], [1.0, 1.0]])
    );
    assert_eq!(
        patch("rgb_curves", json!({"blue": [[0,0], [0,0.5], [1,1]]}))
            .unwrap_err()
            .field
            .as_deref(),
        Some("params.blue")
    );

    let fabric = json!({"source": [-0.0,0.125,0.5], "target": [0,0.25,0.75], "radius": 0.12});
    let logo = json!({"source": [0.125,0.125,0.5], "target": [0.125,0.125,0.5], "radius": 0.08});
    let anchors = |anchors| patch("selective_color", json!({"anchors": anchors}));
    let candidate = anchors([&logo, &fabric]).unwrap();
    assert_eq!(
        candidate.digest(),
        anchors([&fabric, &logo]).unwrap().digest()
    );
    assert_eq!(
        candidate.operations[0].params["anchors"][0]["source"],
        json!([0.0, 0.125, 0.5])
    );
    assert_eq!(candidate.operations[0].params["strength"], json!(1.0));
    for values in [
        json!([fabric, fabric]),
        json!([{"source": [0,0,0], "target": [1,0,0], "radius": 0}]),
        json!([{"source": [0,0,0], "target": [17,0,0], "radius": 0.1}]),
        json!([{"source": [0,0], "target": [1,0,0], "radius": 0.1}]),
        json!([{"source": [0,0,0], "target": [1,0,0], "radius": 0.1, "extra": true}]),
        json!(vec![logo; 17]),
    ] {
        let error = patch("selective_color", json!({"anchors": values})).unwrap_err();
        assert_eq!(error.field.as_deref(), Some("params.anchors"));
        assert_eq!(error.node_id.as_deref(), Some("color"));
    }
}

#[test]
fn hue_grade_normalizes_centers_and_validates_limits() {
    let base = recipe(InputDomain::SceneLinear, 1);
    let grade_version = |version, params: Value| {
        base.patch(&[edit(json!({
            "action": "insert",
            "node": {"id": "paint", "type": "hue_grade", "version": version, "params": params, "mask": "region"}
        }))])
    };
    let grade = |params| grade_version(1, params);
    let signed = grade(json!({"center_degrees": -95, "shift_degrees": 10})).unwrap();
    let canonical = grade(json!({"center_degrees": 265, "shift_degrees": 10})).unwrap();
    assert_eq!(signed.operations[0].params["center_degrees"], json!(265.0));
    assert_eq!(signed.digest(), canonical.digest());
    assert_eq!(
        grade(json!({"center_degrees": 360})).unwrap().digest(),
        grade(json!({})).unwrap().digest()
    );

    for (params, field) in [
        (json!({"center_degrees": 361}), "params.center_degrees"),
        (json!({"width_degrees": 0}), "params.width_degrees"),
        (json!({"shift_degrees": 181}), "params.shift_degrees"),
        (json!({"chroma_factor": -1}), "params.chroma_factor"),
        (json!({"chroma_factor": f64::NAN}), "params.chroma_factor"),
    ] {
        let error = grade(params).unwrap_err();
        assert_eq!(error.code, "invalid_parameter");
        assert_eq!(error.field.as_deref(), Some(field));
    }
    assert!(
        !grade(json!({})).unwrap().operations[0]
            .params
            .contains_key("lightness_delta")
    );
    let grade_v2 = grade_version(2, json!({})).unwrap();
    assert_eq!(grade_v2.operations[0].params["lightness_delta"], json!(0.0));
    assert_eq!(
        grade_v2.operations[0].params["feather_fraction"],
        json!(1.0)
    );
    for (field, value) in [("lightness_delta", 1.01), ("feather_fraction", 0.0)] {
        let error = grade_version(2, json!({(field): value})).unwrap_err();
        assert_eq!(error.code, "invalid_parameter");
        let expected = format!("params.{field}");
        assert_eq!(error.field.as_deref(), Some(expected.as_str()));
    }
}

#[test]
fn rgb_matrix_normalizes_gains_and_keeps_the_node_editable() {
    let base = recipe(InputDomain::SceneLinear, 1);
    let insert = |params: Value| {
        base.patch(&[edit(json!({
            "action": "insert",
            "node": {"id": "warmth", "type": "rgb_matrix", "version": 1, "params": params, "mask": "highlights"}
        }))])
        .unwrap()
    };
    let identity = insert(json!({}));
    assert_eq!(
        identity.digest(),
        insert(json!({"gains": [1, 1, 1]})).digest()
    );
    let gains = insert(json!({"gains": [1.125, 1, 0.875]}));
    let matrix = insert(json!({"matrix": [[1.125, -0.0, 0], [0, 1, 0], [0, 0, 0.875]]}));
    assert_eq!(gains, matrix);
    assert_eq!(gains.digest(), matrix.digest());
    assert!(!gains.operations[0].params.contains_key("gains"));

    let softened = gains
        .patch(&[edit(json!({
            "action": "set", "node_id": "warmth", "params": {"gains": [1.0625, 1, 0.9375]}
        }))])
        .unwrap();
    let node = &softened.operations[0];
    assert_eq!(node.id, "warmth");
    assert_eq!(node.mask.as_deref(), Some("highlights"));
    assert_eq!(
        node.params["matrix"],
        json!([[1.0625, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.9375]])
    );
}

#[test]
fn rgb_matrix_rejects_invalid_parameters() {
    let base = recipe(InputDomain::SceneLinear, 1);
    for (params, field) in [
        (json!({"matrix": [[1, 0, 0], [0, 1, 0]]}), "params.matrix"),
        (
            json!({"matrix": [[1, 0, 0, 0], [0, 1, 0], [0, 0, 1]]}),
            "params.matrix",
        ),
        (
            json!({"matrix": [[f64::INFINITY, 0, 0], [0, 1, 0], [0, 0, 1]]}),
            "params.matrix",
        ),
        (json!({"gains": [1, 2]}), "params.gains"),
        (json!({"gains": [1, 2, 3, 4]}), "params.gains"),
        (json!({"gains": [1, f64::NAN, 3]}), "params.gains"),
        (
            json!({"matrix": [[1, 0, 0], [0, 1, 0], [0, 0, 1]], "gains": [1, 1, 1]}),
            "params.gains",
        ),
    ] {
        let error = base
            .patch(&[edit(json!({
                "action": "insert",
                "node": {"id": "grade", "type": "rgb_matrix", "version": 1, "params": params}
            }))])
            .unwrap_err();
        assert_eq!(error.code, "invalid_parameter");
        assert_eq!(error.field.as_deref(), Some(field));
        assert_eq!(error.node_id.as_deref(), Some("grade"));
    }
}
