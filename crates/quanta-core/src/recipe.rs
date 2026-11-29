use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Result, Stage, ViewTransform, digest_json, operation, operation_schema};

// Packaging-only releases preserve the renderer identity used by saved recipes.
pub const LEGACY_RENDERER_VERSION: &str = "1.0.0";
pub const RENDERER_VERSION: &str = "2.0.0";
pub type Parameters = BTreeMap<String, Value>;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputDomain {
    DisplayReferred,
    SceneLinear,
    Raw,
}

#[derive(
    Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize, JsonSchema,
)]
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
        Self::for_renderer(domain, RENDERER_VERSION).expect("active renderer has a baseline")
    }

    pub fn for_renderer(domain: InputDomain, renderer_version: &str) -> Result<Self> {
        if !renderer_available(renderer_version) {
            return Err(unavailable_renderer(renderer_version));
        }
        let legacy = renderer_version == LEGACY_RENDERER_VERSION;
        let working_space = match (domain, legacy) {
            (InputDomain::DisplayReferred, true) => "srgb-display",
            (InputDomain::DisplayReferred, false) => "linear-srgb-display",
            _ => "linear-srgb",
        };
        let view = if domain == InputDomain::Raw && !legacy {
            ViewTransform::RawSdrV1.as_str()
        } else {
            "srgb"
        };
        Ok(Self {
            working_space: working_space.into(),
            view: view.into(),
        })
    }
}

pub(crate) fn renderer_available(renderer_version: &str) -> bool {
    matches!(renderer_version, RENDERER_VERSION | LEGACY_RENDERER_VERSION)
}

pub(crate) fn unavailable_renderer(renderer_version: &str) -> Error {
    Error::new(
        "renderer_unavailable",
        format!("Renderer {renderer_version} is required"),
    )
    .field("renderer_version")
    .detail("required_renderer_version", renderer_version)
    .detail("available_renderer_version", RENDERER_VERSION)
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Node {
    /// Stable operation ID within this recipe. Use it to target or anchor edits.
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
    /// Add a new operation with an ID unique in the current recipe.
    Insert {
        node: Node,
        /// Insert after this node in the same stage. Omit to append within the stage.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// Update parameters on an existing operation in place.
    Set {
        node_id: String,
        /// Supply changed parameters. Other parameters and the attached mask are retained.
        params: Parameters,
    },
    /// Replace the target mask of an existing operation in place.
    SetMask {
        node_id: String,
        /// Attach a retained mask ID or clear an optional target with null.
        mask: Option<String>,
    },
    /// Reorder an existing operation within its stage.
    Move {
        node_id: String,
        /// Move after this node in the same stage. Omit to move to the start of the stage.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// Remove the operation with this ID from the candidate recipe.
    Remove { node_id: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
pub struct Recipe {
    pub source: SourceIdentity,
    pub baseline: Baseline,
    pub renderer_version: String,
    /// Editable operation nodes in recipe order.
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
        renderer_available(&self.renderer_version)
    }

    pub fn require_renderer(&self) -> Result<()> {
        if self.renderer_available() {
            return Ok(());
        }
        Err(unavailable_renderer(&self.renderer_version))
    }

    pub fn patch(&self, edits: &[Edit]) -> Result<Self> {
        self.require_renderer()?;
        if self.renderer_version == LEGACY_RENDERER_VERSION {
            return Err(Error::new(
                "migration_required",
                "Create a candidate with the active renderer before editing this historical revision",
            )
            .field("base_revision")
            .detail("required_renderer_version", self.renderer_version.as_str()));
        }
        let mut candidate = self.clone();
        for (index, edit) in edits.iter().enumerate() {
            candidate
                .apply_edit(edit)
                .map_err(|error| error.detail("edit_index", index))?;
        }
        candidate.normalize()?;
        Ok(candidate)
    }

    /// Validates the recipe and expands operation defaults in place.
    pub fn normalize(&mut self) -> Result<()> {
        crate::plan::validate(self, false).map(|_| ())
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
                let (stage, _) = operation::normalize(&mut node, domain, &self.renderer_version)?;
                let index = self.placement(&node.id, stage, after.as_deref(), true)?;
                self.operations.insert(index, node);
            }
            Edit::Set { node_id, params } => {
                let index = self.node_index(node_id)?;
                let node = &mut self.operations[index];
                operation::set_parameters(node, params);
                operation::normalize(node, domain, &self.renderer_version)?;
            }
            Edit::SetMask { node_id, mask } => {
                let index = self.node_index(node_id)?;
                let node = &mut self.operations[index];
                node.mask.clone_from(mask);
                operation::normalize(node, domain, &self.renderer_version)?;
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

pub(crate) fn validate_id(id: &str) -> Result<()> {
    if id.trim().is_empty() {
        return Err(
            Error::new("invalid_parameter", "Operation node ID must be nonempty")
                .field("id")
                .node(id),
        );
    }
    Ok(())
}

pub(crate) fn duplicate_node(id: &str) -> Error {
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
    /// User-visible name stored independently of the revision identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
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
            label: None,
        }
    }
}
