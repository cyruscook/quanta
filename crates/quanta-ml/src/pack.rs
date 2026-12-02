use std::collections::{BTreeMap, BTreeSet};

use quanta_core::{Error, Result, digest_json, sha256};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPackManifest {
    pub schema_version: u32,
    pub id: String,
    pub revision: String,
    pub upstream: ModelPackUpstream,
    pub assets: Vec<ModelPackAsset>,
    pub input: Value,
    pub preprocessing: Value,
    pub output: Value,
    pub runtime: Value,
    pub limits: ModelPackLimits,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPackUpstream {
    pub checkpoint: String,
    pub revision: String,
    pub license: String,
    pub license_url: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPackAsset {
    pub name: String,
    pub kind: String,
    pub sha256: String,
    pub bytes: u64,
    pub url: Option<String>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPackLimits {
    pub max_input_width: u32,
    pub max_input_height: u32,
    pub working_set_bytes: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelPackStatus {
    Installed,
    Downloadable,
    Missing,
    Incompatible,
}

impl ModelPackManifest {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != 1
            || !portable_id(&self.id)
            || self.revision.is_empty()
            || self.upstream.checkpoint.is_empty()
            || self.upstream.revision.is_empty()
            || self.upstream.license.is_empty()
            || !https(&self.upstream.license_url)
        {
            return Err(self.incompatible("Invalid model pack identity or provenance"));
        }
        for (field, object) in [
            ("input", &self.input),
            ("preprocessing", &self.preprocessing),
            ("output", &self.output),
            ("runtime", &self.runtime),
        ] {
            if object.as_object().is_none_or(|fields| fields.is_empty()) {
                return Err(self
                    .incompatible("Model pack contract must be a nonempty object")
                    .field(field));
            }
        }
        if self.limits.max_input_width == 0
            || self.limits.max_input_height == 0
            || self.limits.working_set_bytes == 0
            || self.assets.is_empty()
        {
            return Err(self.incompatible("Invalid model pack limits or missing assets"));
        }
        let mut names = BTreeSet::new();
        let mut bytes = 0_u64;
        for asset in &self.assets {
            if !portable_file_name(&asset.name)
                || !names.insert(asset.name.as_str())
                || asset.kind.is_empty()
                || asset.bytes == 0
                || asset.sha256.len() != 64
                || !asset.sha256.bytes().all(lower_hex)
                || asset.url.as_deref().is_some_and(|url| !https(url))
            {
                return Err(self
                    .incompatible("Invalid model pack asset metadata")
                    .detail("asset", asset.name.as_str()));
            }
            bytes = bytes
                .checked_add(asset.bytes)
                .ok_or_else(|| self.incompatible("Model pack asset sizes overflow"))?;
        }
        if bytes > self.limits.working_set_bytes {
            return Err(self.incompatible("Model pack assets exceed the declared working set"));
        }
        Ok(())
    }

    pub fn digest(&self) -> String {
        digest_json(self)
    }

    pub fn status(&self, assets: &BTreeMap<String, Vec<u8>>) -> ModelPackStatus {
        if self.validate().is_err() {
            return ModelPackStatus::Incompatible;
        }
        if assets.is_empty() {
            if self.assets.iter().all(|asset| asset.url.is_some()) {
                return ModelPackStatus::Downloadable;
            }
            return ModelPackStatus::Missing;
        }
        match verify_pack(self, assets) {
            Ok(()) => ModelPackStatus::Installed,
            Err(error) if error.code == "model_unavailable" => ModelPackStatus::Missing,
            Err(_) => ModelPackStatus::Incompatible,
        }
    }

    fn incompatible(&self, message: &str) -> Error {
        Error::new("model_pack_incompatible", message)
            .field("model")
            .detail("model", self.id.as_str())
            .detail("revision", self.revision.as_str())
    }
}

/// The host chooses a trusted manifest before loading the listed assets.
pub fn verify_pack(manifest: &ModelPackManifest, assets: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    manifest.validate()?;
    for (name, bytes) in assets {
        let asset = manifest
            .assets
            .iter()
            .find(|asset| &asset.name == name)
            .ok_or_else(|| {
                manifest
                    .incompatible("Unexpected model pack asset")
                    .detail("asset", name.as_str())
            })?;
        if bytes.len() as u64 != asset.bytes || sha256(bytes) != asset.sha256 {
            return Err(manifest
                .incompatible("Model pack asset integrity check failed")
                .detail("asset", name.as_str()));
        }
    }
    if let Some(asset) = manifest
        .assets
        .iter()
        .find(|asset| !assets.contains_key(&asset.name))
    {
        return Err(
            Error::new("model_unavailable", "Required model pack asset is missing")
                .field("model")
                .detail("model", manifest.id.as_str())
                .detail("revision", manifest.revision.as_str())
                .detail("asset", asset.name.as_str())
                .retryable(true),
        );
    }
    Ok(())
}

fn portable_id(value: &str) -> bool {
    value.starts_with(|character: char| character.is_ascii_lowercase())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn portable_file_name(value: &str) -> bool {
    value.starts_with(|character: char| character.is_ascii_alphanumeric())
        && value.split('.').all(|part| !part.is_empty())
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-' | b'.')
        })
}

fn lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

fn https(value: &str) -> bool {
    value
        .strip_prefix("https://")
        .is_some_and(|address| !address.is_empty())
        && !value.contains(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn downloaded_assets_must_match_the_trusted_manifest() {
        let mut manifest: ModelPackManifest = serde_json::from_value(json!({
            "schema_version": 1,
            "id": "example-model",
            "revision": "1",
            "upstream": {
                "checkpoint": "example",
                "revision": "abc123",
                "license": "Apache-2.0",
                "license_url": "https://example.org/LICENSE"
            },
            "assets": [{
                "name": "encoder.onnx",
                "kind": "onnx",
                "sha256": sha256(b"abc"),
                "bytes": 3,
                "url": "https://example.org/encoder.onnx"
            }],
            "input": {"profile": "srgb"},
            "preprocessing": {"version": "1"},
            "output": {"type": "float32"},
            "runtime": {"provider": "cpu"},
            "limits": {"max_input_width": 1, "max_input_height": 1, "working_set_bytes": 64}
        }))
        .unwrap();
        let mut assets = BTreeMap::new();
        assert_eq!(manifest.status(&assets), ModelPackStatus::Downloadable);
        assert_eq!(
            verify_pack(&manifest, &assets).unwrap_err().code,
            "model_unavailable"
        );
        manifest.assets[0].url = None;
        assert_eq!(manifest.status(&assets), ModelPackStatus::Missing);

        assets.insert("encoder.onnx".to_owned(), b"wrong length".to_vec());
        assert_eq!(manifest.status(&assets), ModelPackStatus::Incompatible);
        assets.insert("encoder.onnx".to_owned(), b"bca".to_vec());
        assert_eq!(manifest.status(&assets), ModelPackStatus::Incompatible);
        assets.insert("encoder.onnx".to_owned(), b"abc".to_vec());
        assert_eq!(manifest.status(&assets), ModelPackStatus::Installed);
        assets.insert("undeclared.onnx".to_owned(), b"abc".to_vec());
        assert_eq!(manifest.status(&assets), ModelPackStatus::Incompatible);

        manifest.assets[0].name = "../encoder.onnx".to_owned();
        assert_eq!(
            manifest.status(&BTreeMap::new()),
            ModelPackStatus::Incompatible
        );
    }
}
