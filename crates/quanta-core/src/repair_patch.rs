use crate::{Error, Node, PlanStepKind, Recipe, Rect, Result, Stage, digest_json};

pub const REPAIR_PATCH_HEADER: usize = 16 + 64;
const MAX_EDGE: u32 = 512;
pub const MAX_REPAIR_PATCH_BYTES: usize =
    REPAIR_PATCH_HEADER + MAX_EDGE as usize * MAX_EDGE as usize * 16;

pub fn repair_patch_digest(node: &Node) -> Option<&str> {
    (node.kind == "generative_repair" && node.version == 1)
        .then(|| node.params.get("patch")?.as_str())
        .flatten()
}

pub fn repair_input_key(recipe: &Recipe, before: Option<&str>) -> Result<String> {
    let plan = recipe.resolve_plan()?;
    let upstream: Vec<_> = plan
        .steps
        .iter()
        .filter_map(|step| match &step.kind {
            PlanStepKind::Operation { node, stage }
                if matches!(stage, Stage::Optics | Stage::Light | Stage::Detail) =>
            {
                Some(node)
            }
            _ => None,
        })
        .take_while(|node| Some(node.id.as_str()) != before)
        .collect();
    Ok(digest_json(&(
        "repair-working-input-v1",
        &recipe.source,
        &recipe.renderer_version,
        &recipe.baseline,
        upstream,
    )))
}

#[derive(Debug)]
pub struct RepairPatch<'a> {
    pub region: Rect,
    pub input_key: &'a str,
    pixels: &'a [u8],
}

impl<'a> RepairPatch<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        if !(REPAIR_PATCH_HEADER..=MAX_REPAIR_PATCH_BYTES).contains(&bytes.len()) {
            return Err(invalid());
        }
        let word = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("patch word"));
        let region = Rect {
            x: word(0),
            y: word(4),
            width: word(8),
            height: word(12),
        };
        let input_key =
            std::str::from_utf8(&bytes[16..REPAIR_PATCH_HEADER]).map_err(|_| invalid())?;
        let pixels = &bytes[REPAIR_PATCH_HEADER..];
        if !(1..=MAX_EDGE).contains(&region.width)
            || !(1..=MAX_EDGE).contains(&region.height)
            || !input_key
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || pixels.len() != region.width as usize * region.height as usize * 16
        {
            return Err(invalid());
        }
        let patch = Self {
            region,
            input_key,
            pixels,
        };
        if patch.pixels().any(|(rgb, coverage)| {
            !rgb.iter().all(|value| value.is_finite()) || !(0.0..=1.0).contains(&coverage)
        }) {
            return Err(invalid());
        }
        Ok(patch)
    }

    pub fn pixels(&self) -> impl Iterator<Item = ([f32; 3], f32)> + 'a {
        self.pixels.chunks_exact(16).map(|pixel| {
            let channel =
                |at| f32::from_le_bytes(pixel[at..at + 4].try_into().expect("patch channel"));
            ([channel(0), channel(4), channel(8)], channel(12))
        })
    }

    pub fn encode(
        region: Rect,
        input_key: &str,
        pixels: impl IntoIterator<Item = ([f32; 3], f32)>,
    ) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        if input_key.len() != 64
            || !(1..=MAX_EDGE).contains(&region.width)
            || !(1..=MAX_EDGE).contains(&region.height)
        {
            return Err(invalid());
        }
        for value in [region.x, region.y, region.width, region.height] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(input_key.as_bytes());
        for (rgb, coverage) in pixels {
            if bytes.len() >= MAX_REPAIR_PATCH_BYTES {
                return Err(invalid());
            }
            for value in [rgb[0], rgb[1], rgb[2], coverage] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        RepairPatch::parse(&bytes)?;
        Ok(bytes)
    }
}

fn invalid() -> Error {
    Error::new(
        "invalid_artifact",
        "Invalid retained generative repair patch",
    )
}
