use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Rect, Result, Stage, digest_json, operation, operation_schema};

pub const RENDERER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub type Parameters = BTreeMap<String, Value>;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputDomain {
    DisplayReferred,
    SceneLinear,
    Raw,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Transfer {
    Srgb,
    Linear,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Alpha {
    None,
    Straight,
    Premultiplied,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
pub struct Interpretation {
    pub domain: InputDomain,
    pub width: u32,
    pub height: u32,
    pub orientation: u8,
    pub bit_depth: u8,
    pub profile: String,
    pub transfer: Transfer,
    pub alpha: Alpha,
    pub decoder: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
pub struct SourceIdentity {
    pub digest: String,
    pub plane: u32,
    pub interpretation: Interpretation,
}

impl SourceIdentity {
    pub fn fingerprint(&self) -> String {
        digest_json(self)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct Source {
    pub identity: SourceIdentity,
    pub locator: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpretation_override: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub metadata: Value,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
pub struct Baseline {
    pub working_space: String,
    pub view: String,
}

impl Baseline {
    pub fn for_domain(domain: InputDomain) -> Self {
        Self {
            working_space: if domain == InputDomain::DisplayReferred {
                "srgb-display".into()
            } else {
                "linear-srgb".into()
            },
            view: "srgb".into(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u32,
    #[serde(default)]
    pub params: Parameters,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    Insert {
        node: Node,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    Set {
        node_id: String,
        params: Parameters,
    },
    Move {
        node_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    Remove {
        node_id: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
pub struct Recipe {
    pub source: SourceIdentity,
    pub baseline: Baseline,
    pub renderer_version: String,
    pub operations: Vec<Node>,
    #[serde(default)]
    pub dependencies: BTreeSet<String>,
}

impl Recipe {
    pub fn new(source: SourceIdentity) -> Self {
        Self {
            baseline: Baseline::for_domain(source.interpretation.domain),
            source,
            renderer_version: RENDERER_VERSION.into(),
            operations: Vec::new(),
            dependencies: BTreeSet::new(),
        }
    }

    pub fn digest(&self) -> String {
        let operations: Vec<_> = self
            .operations
            .iter()
            .map(|node| (&node.kind, node.version, &node.params, &node.mask))
            .collect();
        digest_json(&(
            1_u32,
            &self.source,
            &self.baseline,
            &self.renderer_version,
            operations,
            &self.dependencies,
        ))
    }

    pub fn renderer_available(&self) -> bool {
        self.renderer_version == RENDERER_VERSION
    }

    pub fn require_renderer(&self) -> Result<()> {
        if self.renderer_available() {
            return Ok(());
        }
        Err(Error::new(
            "renderer_unavailable",
            format!("Renderer {} is required", self.renderer_version),
        )
        .field("renderer_version")
        .detail("required_renderer_version", self.renderer_version.as_str())
        .detail("available_renderer_version", RENDERER_VERSION))
    }

    pub fn patch(&self, edits: &[Edit]) -> Result<Self> {
        self.require_renderer()?;
        let mut candidate = self.clone();
        for (index, edit) in edits.iter().enumerate() {
            candidate
                .apply_edit(edit)
                .map_err(|error| error.detail("edit_index", index))?;
        }
        candidate.normalize()?;
        Ok(candidate)
    }

    /// Validates the resolved graph and expands defaults in place.
    pub fn normalize(&mut self) -> Result<()> {
        let interpretation = &self.source.interpretation;
        let (mut width, mut height) = (interpretation.width, interpretation.height);
        if width == 0 || height == 0 || !(1..=8).contains(&interpretation.orientation) {
            return Err(
                Error::new("invalid_source", "Invalid source dimensions or orientation")
                    .field("source.interpretation"),
            );
        }
        if interpretation.orientation >= 5 {
            std::mem::swap(&mut width, &mut height);
        }
        let mut previous = Stage::Sensor;
        let mut ids = BTreeSet::new();
        for node in &mut self.operations {
            validate_id(&node.id)?;
            if !ids.insert(node.id.clone()) {
                return Err(duplicate_node(&node.id));
            }
            let stage = operation::normalize(node, interpretation.domain)?;
            if stage < previous {
                return Err(
                    Error::new("invalid_order", "Operation stage is out of order")
                        .field("operations")
                        .node(&node.id),
                );
            }
            previous = stage;
            match node.kind.as_str() {
                "crop" => {
                    let dimensions = Rect {
                        x: node.params["x"].as_u64().unwrap() as u32,
                        y: node.params["y"].as_u64().unwrap() as u32,
                        width: node.params["width"].as_u64().unwrap() as u32,
                        height: node.params["height"].as_u64().unwrap() as u32,
                    };
                    if !dimensions.fits(width, height) {
                        let field = if dimensions.x >= width {
                            "params.x"
                        } else if dimensions.y >= height {
                            "params.y"
                        } else if dimensions.width > width - dimensions.x {
                            "params.width"
                        } else {
                            "params.height"
                        };
                        return Err(Error::new(
                            "invalid_parameter",
                            "Crop exceeds incoming canvas",
                        )
                        .field(field)
                        .node(&node.id)
                        .detail("incoming_width", width)
                        .detail("incoming_height", height));
                    }
                    (width, height) = (dimensions.width, dimensions.height);
                }
                "rotate" if node.params["degrees"].as_i64().unwrap() % 180 != 0 => {
                    std::mem::swap(&mut width, &mut height);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn apply_edit(&mut self, edit: &Edit) -> Result<()> {
        let domain = self.source.interpretation.domain;
        match edit {
            Edit::Insert { node, after } => {
                validate_id(&node.id)?;
                if self.operations.iter().any(|item| item.id == node.id) {
                    return Err(duplicate_node(&node.id));
                }
                let mut node = node.clone();
                let stage = operation::normalize(&mut node, domain)?;
                let index = self.placement(&node.id, stage, after.as_deref(), true)?;
                self.operations.insert(index, node);
            }
            Edit::Set { node_id, params } => {
                let index = self.node_index(node_id)?;
                let node = &mut self.operations[index];
                node.params.extend(params.clone());
                operation::normalize(node, domain)?;
            }
            Edit::Move { node_id, after } => {
                let index = self.node_index(node_id)?;
                let node = self.operations.remove(index);
                let stage = operation_schema(&node.kind, node.version)?.stage;
                let index = self.placement(node_id, stage, after.as_deref(), false)?;
                self.operations.insert(index, node);
            }
            Edit::Remove { node_id } => {
                let index = self.node_index(node_id)?;
                self.operations.remove(index);
            }
        }
        Ok(())
    }

    fn node_index(&self, id: &str) -> Result<usize> {
        self.operations
            .iter()
            .position(|node| node.id == id)
            .ok_or_else(|| {
                Error::new("node_not_found", "Operation node does not exist")
                    .field("node_id")
                    .node(id)
            })
    }

    fn placement(
        &self,
        node_id: &str,
        stage: Stage,
        after: Option<&str>,
        append_in_stage: bool,
    ) -> Result<usize> {
        if let Some(after) = after {
            let index = self
                .node_index(after)
                .map_err(|error| error.field("after").node(node_id).detail("anchor", after))?;
            let anchor = &self.operations[index];
            if operation_schema(&anchor.kind, anchor.version)?.stage != stage {
                return Err(Error::new(
                    "invalid_order",
                    "Placement anchor must be in the same stage",
                )
                .field("after")
                .node(node_id)
                .detail("anchor", after));
            }
            return Ok(index + 1);
        }
        for (index, node) in self.operations.iter().enumerate() {
            let other = operation_schema(&node.kind, node.version)?.stage;
            if other > stage || (!append_in_stage && other == stage) {
                return Ok(index);
            }
        }
        Ok(self.operations.len())
    }
}

fn validate_id(id: &str) -> Result<()> {
    if id.trim().is_empty() {
        return Err(
            Error::new("invalid_parameter", "Operation node ID must be nonempty")
                .field("id")
                .node(id),
        );
    }
    Ok(())
}

fn duplicate_node(id: &str) -> Error {
    Error::new("duplicate_node", "Operation node ID is already used")
        .field("id")
        .node(id)
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
pub struct Revision {
    pub id: String,
    pub parent: Option<String>,
    pub recipe: Recipe,
    pub recipe_digest: String,
}

impl Revision {
    pub fn new(parent: Option<String>, recipe: Recipe) -> Self {
        let recipe_digest = recipe.digest();
        let node_ids: Vec<_> = recipe.operations.iter().map(|node| &node.id).collect();
        let id = digest_json(&(1_u32, &parent, &recipe_digest, node_ids));
        Self {
            id,
            parent,
            recipe,
            recipe_digest,
        }
    }
}
