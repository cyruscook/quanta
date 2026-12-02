use std::{env, fs, io::Write, path::PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use quanta_core::{Error, Result};
use quanta_service::{Command, Service};
use rmcp::model::{CallToolResult, Icon, IconTheme, JsonObject, MetaObject, Tool, ToolAnnotations};
use serde_json::{Value, json};

use crate::review_app::{RESOURCE_URI, Sessions};

pub const HOME: &str = "quanta_studio";
pub const FILE: &str = "quanta_photo";
pub const MENTIONS: &str = "quanta_workflow_search";
pub const READ: &str = "quanta_preferences";
pub const UPDATE: &str = "quanta_preferences_update";
pub const RESUME: &str = "quanta_review_resume";
pub const PREFIX: &str = "quanta://workflows/";

fn object(value: Value) -> JsonObject {
    value.as_object().expect("schema object").clone()
}

fn fields(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn comparison() -> Value {
    json!({"type":"string","title":"Initial comparison view","enum":["Side by side","Wipe","Baseline","Revision"]})
}

pub fn tools() -> Vec<Tool> {
    let blank = fields(json!({}), &[]);
    let text = json!({"type":"string","minLength":1});
    let file = fields(
        json!({"name":text,"resourceUri":text}),
        &["name", "resourceUri"],
    );
    let mut result = Vec::new();
    for (name, title, input, entrypoints) in [
        (
            HOME,
            "Quanta",
            blank.clone(),
            json!([{"type":"global"},{"type":"thread"}]),
        ),
        (
            FILE,
            "Quanta Photo",
            fields(json!({"file":file}), &["file"]),
            json!([{"type":"file","extensions":[".jpg",".jpeg",".png",".quantabrief"]}]),
        ),
        (
            MENTIONS,
            "Find photographic workflows",
            fields(json!({"query":{"type":"string"}}), &["query"]),
            Value::Null,
        ),
        (
            RESUME,
            "Resume a photo review",
            fields(json!({"id":text,"project":text}), &["id", "project"]),
            Value::Null,
        ),
        (
            BRIEF,
            "Ask the photographer for an edit brief",
            blank.clone(),
            Value::Null,
        ),
        (
            LOCATION,
            "Locate the opened file",
            blank.clone(),
            Value::Null,
        ),
        (READ, "Review preferences", blank, Value::Null),
        (
            UPDATE,
            "Update review preferences",
            fields(
                json!({"set":fields(json!({"comparison":comparison()}), &["comparison"])}),
                &["set"],
            ),
            Value::Null,
        ),
    ] {
        let mut metadata = json!({"ui":{"visibility":["app"]}});
        if name == BRIEF {
            metadata["ui"]["visibility"] = json!(["model"]);
        }
        if !entrypoints.is_null() {
            metadata["ui"]["resourceUri"] = json!(RESOURCE_URI);
            metadata["openai/ui"] = json!({"entrypoints":entrypoints});
        }
        let mut tool = Tool::new(name, title, object(input))
            .with_title(title)
            .with_annotations(ToolAnnotations::new().read_only(name != UPDATE))
            .with_meta(MetaObject(object(metadata)));
        if name == HOME || name == FILE {
            let themed_icon = |theme, svg: &[u8]| {
                Icon::new(format!(
                    "data:image/svg+xml;base64,{}",
                    STANDARD.encode(svg)
                ))
                .with_mime_type("image/svg+xml")
                .with_theme(theme)
            };
            tool = tool.with_icons(vec![
                themed_icon(
                    IconTheme::Light,
                    include_bytes!("../../../viewer/site/assets/quanta.svg"),
                ),
                themed_icon(
                    IconTheme::Dark,
                    include_bytes!("../../../viewer/site/assets/Quanta-Q-Dark.svg"),
                ),
            ]);
        }
        let schema = match name {
            READ => Some(fields(
                json!({"schema":{"type":"object"},"values":{"type":"object"}}),
                &["schema", "values"],
            )),
            UPDATE => Some(fields(json!({"values":{"type":"object"}}), &["values"])),
            _ => None,
        };
        if let Some(schema) = schema {
            tool = tool.with_raw_output_schema(object(schema).into());
        }
        result.push(tool);
    }
    result
}

fn invalid() -> Error {
    Error::new("invalid_request", "Invalid studio request.")
}

fn preferences_path() -> Result<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
        .ok_or_else(|| {
            Error::new(
                "preferences_unavailable",
                "The preferences folder is unavailable.",
            )
        })?;
    Ok(base.join("quanta/review-preferences.json"))
}

fn storage_error(_: std::io::Error) -> Error {
    Error::new(
        "preferences_unavailable",
        "Could not access Quanta review preferences.",
    )
}

pub fn preference() -> Result<String> {
    match fs::read(preferences_path()?) {
        Ok(data) => serde_json::from_slice::<String>(&data)
            .ok()
            .filter(|v| valid_view(v))
            .ok_or_else(invalid),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("Side by side".into()),
        Err(e) => Err(storage_error(e)),
    }
}

fn valid_view(s: &str) -> bool {
    matches!(s, "Side by side" | "Wipe" | "Baseline" | "Revision")
}

pub fn call(
    name: &str,
    arguments: Value,
    service: &Service,
    sessions: &Sessions,
) -> Result<CallToolResult> {
    if name == crate::project::TOOL {
        return crate::project::call(arguments, service, sessions);
    }
    let body = match name {
        HOME | FILE | MENTIONS => {
            let recipes = service.execute(Command::Discover, json!({}))?;
            let mut items = Vec::new();
            let query = if name == MENTIONS {
                arguments["query"]
                    .as_str()
                    .ok_or_else(invalid)?
                    .to_lowercase()
            } else {
                String::new()
            };
            for recipe in recipes["recipes"].as_array().ok_or_else(invalid)? {
                let id = recipe["intent"].as_str().ok_or_else(invalid)?;
                let title = recipe["title"].as_str().ok_or_else(invalid)?;
                let description = recipe["description"].as_str().ok_or_else(invalid)?;
                if format!("{title} {description} {id}")
                    .to_lowercase()
                    .contains(&query)
                {
                    items.push(json!({"type":"resource_link","uri":format!("{PREFIX}{id}"),"name":title,"description":description,"mimeType":"application/json"}));
                }
            }
            if name == MENTIONS {
                json!({"items":items})
            } else {
                let file = if name == FILE {
                    let f = &arguments["file"];
                    if ["name", "resourceUri"]
                        .iter()
                        .any(|key| f[key].as_str().is_none_or(|v| v.trim().is_empty()))
                    {
                        return Err(invalid());
                    }
                    json!({"name":f["name"],"resourceUri":f["resourceUri"]})
                } else {
                    Value::Null
                };
                json!({"studio":true,"workflows":items,"reviews":sessions.recent()?,"file":file})
            }
        }
        RESUME => {
            return sessions.resume(
                service,
                arguments["project"].as_str().ok_or_else(invalid)?,
                arguments["id"].as_str().ok_or_else(invalid)?,
            );
        }
        READ => {
            json!({"schema":fields(json!({"comparison":comparison()}), &["comparison"]),"values":{"comparison":preference()?}})
        }
        UPDATE => {
            let view = arguments["set"]["comparison"]
                .as_str()
                .filter(|s| valid_view(s))
                .ok_or_else(invalid)?;
            if arguments["set"].as_object().is_none_or(|s| s.len() != 1) {
                return Err(invalid());
            }
            let path = preferences_path()?;
            let dir = path.parent().expect("preferences parent");
            fs::create_dir_all(dir).map_err(storage_error)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(storage_error)?;
            temp.write_all(json!(view).to_string().as_bytes())
                .map_err(storage_error)?;
            temp.persist(path).map_err(|e| storage_error(e.error))?;
            json!({"values":{"comparison":view}})
        }
        _ => return Err(invalid()),
    };
    Ok(CallToolResult::structured(body))
}

pub const BRIEF: &str = "quanta_edit_brief";
pub const LOCATION: &str = "quanta_opened_file";

pub async fn brief(
    request: &rmcp::model::CallToolRequestParams,
    context: &rmcp::service::RequestContext<rmcp::RoleServer>,
) -> std::result::Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
    use rmcp::model::{CustomRequest, InputRequiredResult, ServerRequest};
    let error = |message| rmcp::ErrorData::invalid_params(message, None);
    let caps = json!(context.client_capabilities());
    let modern = context
        .protocol_version()
        .is_some_and(|v| v >= rmcp::model::ProtocolVersion::V_2026_07_28);
    let form = caps
        .pointer("/extensions/openai~1elicitation/form")
        .or_else(|| caps.pointer("/experimental/openai~1elicitation/form"))
        .is_some_and(Value::is_object);
    if !form
        || (modern
            && !caps
                .pointer("/elicitation/form")
                .is_some_and(Value::is_object))
    {
        return Ok(
            CallToolResult::success(vec![rmcp::model::ContentBlock::text(
                "Ask the photographer which details to emphasize and what should remain natural.",
            )])
            .into(),
        );
    }
    let schema = fields(
        json!({
            "direction":{"type":"string","title":"Editing direction","oneOf":[
                {"const":"natural","title":"Natural","description":"Keep color and contrast close to the original."},
                {"const":"expressive","title":"Expressive","description":"Explore a stronger tonal or color treatment."}]},
            "notes":{"type":"string","title":"What should the edit preserve?","maxLength":1200,
                "x-openai-suggestions":[{"const":"Keep skin tones natural","title":"Natural skin tones"},{"const":"Keep detail in the highlights","title":"Highlight detail"}]},
            "reference":{"type":"string","format":"uri","title":"Reference photograph (optional)",
                "x-openai-input":{"type":"resource","options":[],"userOptions":{"kind":"file","accept":["image/*"]}}}
        }),
        &["direction"],
    );
    let message = "How would you like to develop this photograph?";
    let answer = if modern {
        if let Some(responses) = &request.input_responses {
            responses
                .get("brief")
                .cloned()
                .ok_or_else(|| error("Missing brief response"))?
        } else {
            let form = json!({
                "method":"elicitation/create",
                "params":{
                    "mode":"form", "message":message, "requestedSchema":{"type":"object","properties":{}},
                    "_meta":{"openai/elicitation":{"requestedSchema":schema}}
                }
            });
            let result: InputRequiredResult = serde_json::from_value(json!({
                "resultType":"input_required","inputRequests":{"brief":form}
            }))
            .map_err(|_| rmcp::ErrorData::internal_error("Invalid brief form", None))?;
            return Ok(result.into());
        }
    } else {
        let answer = context
            .peer
            .send_request(ServerRequest::CustomRequest(CustomRequest::new(
                "openai/elicitation/create",
                Some(json!({"mode":"form","message":message,"requestedSchema":schema})),
            )))
            .await
            .map_err(|_| error("The host could not present the edit brief"))?;
        json!(answer)
    };
    match answer["action"].as_str() {
        Some("accept") => {
            let direction = answer["content"]["direction"]
                .as_str()
                .filter(|s| matches!(*s, "natural" | "expressive"))
                .ok_or_else(|| error("Invalid editing direction"))?;
            let notes = answer["content"]
                .get("notes")
                .map(|v| {
                    v.as_str()
                        .filter(|s| s.chars().count() <= 1200)
                        .ok_or_else(|| error("Invalid brief notes"))
                })
                .transpose()?;
            let reference = answer["content"]
                .get("reference")
                .map(|v| {
                    v.as_str()
                        .filter(|s| !s.trim().is_empty() && s.len() <= 8192)
                        .ok_or_else(|| error("Invalid reference photograph"))
                })
                .transpose()?;
            Ok(CallToolResult::structured(
                json!({"direction":direction,"notes":notes,"reference":reference}),
            )
            .into())
        }
        Some("cancel" | "decline") => {
            Ok(
                CallToolResult::success(vec![rmcp::model::ContentBlock::text(
                    "The photographer skipped the edit brief.",
                )])
                .into(),
            )
        }
        _ => Err(error("Invalid form response")),
    }
}
