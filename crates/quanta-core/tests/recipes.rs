use quanta_core::{
    Alpha, Edit, InputDomain, Interpretation, Recipe, Revision, SourceIdentity, Transfer,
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
