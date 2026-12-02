use serde_json::Value;

use crate::{Error, Node, Rect, Result};

pub const MAX_STYLE_EDGE: u32 = 1024;
pub const STYLE_PATCH_EDGE: u32 = 256;
const MAX_STYLE_PATCHES: usize = (MAX_STYLE_EDGE / STYLE_PATCH_EDGE).pow(2) as usize;

pub fn style_patch_regions(width: u32, height: u32) -> Result<Vec<Rect>> {
    let allowed = 1..=MAX_STYLE_EDGE;
    if !allowed.contains(&width) || !allowed.contains(&height) {
        return Err(Error::new(
            "resource_limit",
            "Style result exceeds the supported source grid",
        )
        .detail("max_edge", MAX_STYLE_EDGE));
    }
    let stride = STYLE_PATCH_EDGE as usize;
    let areas = (0..height).step_by(stride).flat_map(move |y| {
        (0..width).step_by(stride).map(move |x| Rect {
            x,
            y,
            width: (width - x).min(STYLE_PATCH_EDGE),
            height: (height - y).min(STYLE_PATCH_EDGE),
        })
    });
    Ok(areas.collect())
}

pub fn tiled_pixel_operation(kind: &str) -> bool {
    matches!(kind, "reference_style" | "learned_denoise")
}

pub fn style_patch_digests(node: &Node) -> impl Iterator<Item = &str> {
    (tiled_pixel_operation(&node.kind) && node.version == 1)
        .then(|| node.params.get("patches")?.as_array())
        .flatten()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

pub(crate) fn normalize_patch_digests(value: &Value) -> std::result::Result<Value, String> {
    let valid = |value: &Value| {
        value.as_str().is_some_and(|digest| {
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
    };
    if !value.as_array().is_some_and(|items| {
        (1..=MAX_STYLE_PATCHES).contains(&items.len()) && items.iter().all(valid)
    }) {
        return Err(
            "Expected up to sixteen lowercase SHA-256 patch digests in row-major order".into(),
        );
    }
    Ok(value.clone())
}

pub fn validate_style_patches<'a>(
    recipe: &crate::Recipe,
    node: &Node,
    mut load: impl FnMut(&str) -> Result<crate::RepairPatch<'a>>,
) -> Result<()> {
    let source = &recipe.source.interpretation;
    let regions = style_patch_regions(source.width, source.height)?;
    let digests = style_patch_digests(node).collect::<Vec<_>>();
    let invalid = || {
        Error::new(
            "invalid_artifact",
            "Retained patches must cover the original source grid",
        )
        .field("params.patches")
        .node(&node.id)
    };
    if digests.len() != regions.len() {
        return Err(invalid());
    }
    let input_key = crate::repair_input_key(recipe, Some(&node.id))?;
    for (digest, region) in digests.into_iter().zip(regions) {
        let patch = load(digest)?;
        if patch.region != region {
            return Err(invalid());
        }
        if patch.input_key != input_key {
            let (code, message) = if node.kind == "learned_denoise" {
                (
                    "stale_denoise_result",
                    "Upstream pixels changed. Propose a new denoising result.",
                )
            } else {
                (
                    "stale_style_result",
                    "Upstream pixels changed. Propose a new reference style.",
                )
            };
            return Err(Error::new(code, message)
                .field("params.patches")
                .node(&node.id));
        }
    }
    Ok(())
}
