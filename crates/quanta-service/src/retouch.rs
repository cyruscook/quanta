use std::collections::BTreeSet;

use quanta_core::{Edit, Error, Parameters, Result};
use quanta_render::point_to_source;
use quanta_store::Manifest;
use serde_json::{Value, json};

pub(crate) fn resolve_edit_frames(
    manifest: &Manifest,
    base: &str,
    edits: &mut [Edit],
) -> Result<()> {
    let revision = manifest.revision(base)?;
    let mut retouch: BTreeSet<String> = revision
        .recipe
        .operations
        .iter()
        .filter(|node| is_retouch(&node.kind))
        .map(|node| node.id.clone())
        .collect();
    for (index, edit) in edits.iter_mut().enumerate() {
        let result = match edit {
            Edit::Insert { node, .. } if is_retouch(&node.kind) => {
                retouch.insert(node.id.clone());
                resolve_points(manifest, &node.id, &mut node.params, true)
            }
            Edit::Set { node_id, params } if retouch.contains(node_id) => {
                resolve_points(manifest, node_id, params, false)
            }
            Edit::Remove { node_id } => {
                retouch.remove(node_id);
                Ok(())
            }
            _ => Ok(()),
        };
        result.map_err(|error| error.detail("edit_index", index))?;
    }
    Ok(())
}

fn is_retouch(kind: &str) -> bool {
    matches!(kind, "clone" | "heal")
}

fn resolve_points(
    manifest: &Manifest,
    node: &str,
    params: &mut Parameters,
    insert: bool,
) -> Result<()> {
    let source = params.contains_key("source");
    let target = params.contains_key("target");
    let frame = params.get("frame");
    if !insert && !source && !target && frame.is_none() {
        return Ok(());
    }
    let frame = frame
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(node, "frame", "Name the frame for the retouch coordinates"))?;
    if frame == "source" {
        return Ok(());
    }
    if !source || !target {
        return Err(invalid(
            node,
            "frame",
            "Supply both points when using an observed frame",
        ));
    }
    let observed = manifest
        .frame(frame)
        .map_err(|error| error.field("params.frame").node(node))?;
    if observed.source_fingerprint != manifest.source.identity.fingerprint() {
        return Err(Error::new(
            "frame_mismatch",
            "The retained frame belongs to a different source interpretation",
        )
        .field("params.frame")
        .node(node)
        .detail("frame", frame));
    }
    for name in ["source", "target"] {
        let point: [f64; 2] = serde_json::from_value(params[name].clone())
            .map_err(|_| invalid(node, name, "Expected a pair of finite coordinates"))?;
        let resolved = point_to_source(observed, point)
            .map_err(|error| error.field(format!("params.{name}")).node(node))?;
        params.insert(name.into(), json!(resolved));
    }
    params.insert("frame".into(), Value::from("source"));
    Ok(())
}

fn invalid(node: &str, field: &str, message: &str) -> Error {
    Error::new("invalid_parameter", message)
        .field(format!("params.{field}"))
        .node(node)
}
