use std::collections::BTreeMap;

use quanta_core::{Edit, Error, Frame, Parameters, Result, normalize_remove_guides};
use quanta_render::point_to_source;
use quanta_store::Manifest;
use serde_json::{Value, json};

pub(crate) fn resolve_edit_frames(
    manifest: &Manifest,
    base: &str,
    edits: &mut [Edit],
) -> Result<()> {
    let revision = manifest.revision(base)?;
    let mut retouch: BTreeMap<_, _> = revision
        .recipe
        .operations
        .iter()
        .filter_map(|node| coordinate_kind(&node.kind).map(|kind| (node.id.clone(), kind)))
        .collect();
    for (index, edit) in edits.iter_mut().enumerate() {
        let result = match edit {
            Edit::Insert { node, .. } => coordinate_kind(&node.kind).map_or(Ok(()), |kind| {
                retouch.insert(node.id.clone(), kind);
                kind.resolve(manifest, &node.id, &mut node.params, true)
            }),
            Edit::Set { node_id, params } => retouch.get(node_id).map_or(Ok(()), |kind| {
                kind.resolve(manifest, node_id, params, false)
            }),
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

#[derive(Clone, Copy)]
enum Coordinates {
    Points,
    Guides,
}

impl Coordinates {
    fn resolve(
        &self,
        manifest: &Manifest,
        node: &str,
        params: &mut Parameters,
        insert: bool,
    ) -> Result<()> {
        match self {
            Self::Points => resolve_points(manifest, node, params, insert),
            Self::Guides => resolve_guides(manifest, node, params),
        }
    }
}

fn coordinate_kind(kind: &str) -> Option<Coordinates> {
    match kind {
        "clone" | "heal" => Some(Coordinates::Points),
        "remove" => Some(Coordinates::Guides),
        _ => None,
    }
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
    let observed = observed_frame(manifest, node, frame)?;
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

fn resolve_guides(manifest: &Manifest, node: &str, params: &mut Parameters) -> Result<()> {
    let Some(frame) = params.get("frame") else {
        return Ok(());
    };
    let frame = frame
        .as_str()
        .ok_or_else(|| invalid(node, "frame", "Name the frame for the guide coordinates"))?;
    if frame == "source" {
        return Ok(());
    }

    let guides = params
        .get("guides")
        .ok_or_else(|| invalid(node, "frame", "Supply guides when using an observed frame"))?;
    let guides =
        normalize_remove_guides(guides).map_err(|message| invalid(node, "guides", &message))?;
    let mut guides: Vec<Vec<[f64; 2]>> = serde_json::from_value(guides).map_err(|_| {
        invalid(
            node,
            "guides",
            "Expected polylines of finite coordinate pairs",
        )
    })?;
    let observed = observed_frame(manifest, node, frame)?;
    for line in &mut guides {
        for point in line {
            *point = point_to_source(observed, *point)
                .map_err(|error| error.field("params.guides").node(node))?;
        }
    }
    params.insert("guides".into(), json!(guides));
    params.insert("frame".into(), Value::from("source"));
    Ok(())
}

fn observed_frame<'a>(manifest: &'a Manifest, node: &str, frame: &str) -> Result<&'a Frame> {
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
    Ok(observed)
}

fn invalid(node: &str, field: &str, message: &str) -> Error {
    Error::new("invalid_parameter", message)
        .field(format!("params.{field}"))
        .node(node)
}
