mod history;
mod project;
mod review_app;
mod studio;

use std::{fs::File, io::Read, sync::Arc};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use quanta_service::{Command, ErrorEnvelope, Service};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorCode,
        Implementation, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
        ProgressNotificationParam, ReadResourceRequestParams, ReadResourceResponse,
        ReadResourceResult, ServerCapabilities, ServerConfig, Tool,
    },
    service::{QuitReason, RequestContext},
    transport::stdio,
};
use serde_json::{Value, json};

use review_app::{AppTool, Sessions};

const MAX_ACTIVE_REQUESTS: usize = 20;
const MAX_REVIEW_WAITS: usize = 8;

struct Quanta {
    service: Arc<Service>,
    requests: Arc<tokio::sync::Semaphore>,
    review_waits: Arc<tokio::sync::Semaphore>,
    review_sessions: Arc<Sessions>,
}

#[derive(Clone, Copy)]
enum ToolCall {
    Studio(&'static str),
    Command(Command),
    App(AppTool),
}

impl ToolCall {
    fn find(name: &str) -> Option<Self> {
        Command::ALL
            .into_iter()
            .find(|command| command.mcp_name() == name)
            .map(Self::Command)
            .or_else(|| {
                AppTool::ALL
                    .into_iter()
                    .find(|tool| tool.name() == name)
                    .map(Self::App)
            })
            .or_else(|| {
                [
                    project::TOOL,
                    studio::HOME,
                    studio::FILE,
                    studio::RESUME,
                    studio::MENTIONS,
                    studio::READ,
                    studio::UPDATE,
                ]
                .into_iter()
                .find(|n| *n == name)
                .map(Self::Studio)
            })
    }
}

impl ServerHandler for Quanta {
    fn get_info(&self) -> ServerConfig {
        let extensions = [
            (
                "openai/mentions".into(),
                json!({"searchTool":studio::MENTIONS})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
            (
                "openai/settings".into(),
                json!({"readTool":studio::READ,"updateTool":studio::UPDATE})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
            (
                review_app::UI_EXTENSION.to_owned(),
                serde_json::Map::from_iter([(
                    "mimeTypes".to_owned(),
                    json!([review_app::RESOURCE_MIME]),
                )]),
            ),
        ]
        .into();
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_extensions_with(extensions)
                .build(),
        )
            .with_server_info(Implementation::new("quanta-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                concat!(
                    "Use quanta_review_create to show retained revisions and their baselines for human review. ",
                    "Use quanta_review_app_open to reopen an existing review, and share its local Studio URL ",
                    "when an embedded review is unavailable. Use quanta_review_wait or quanta_review_read ",
                    "to retrieve the reviewer's submitted comments before acting on feedback.",
                ),
            )
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(
            Command::ALL
                .iter()
                .map(|command| {
                    let tool = Tool::new(
                        command.mcp_name(),
                        command.description(),
                        command.input_schema(),
                    )
                    .with_raw_output_schema(command.output_schema().into());
                    if *command == Command::ReviewCreate {
                        tool.with_meta(review_app::launch_tool_meta())
                    } else {
                        tool.with_meta(review_app::model_tool_meta())
                    }
                })
                .chain(AppTool::ALL.into_iter().map(AppTool::definition))
                .chain(studio::tools())
                .chain([project::definition()])
                .collect(),
        ))
    }

    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(vec![
            review_app::resource(),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if let Some(id) = request.uri.strip_prefix(studio::PREFIX) {
            let recipe = self
                .service
                .execute(Command::Discover, json!({"intent":id}))
                .map_err(|_| {
                    ErrorData::resource_not_found("Unknown photographic workflow", None)
                })?;
            return Ok(ReadResourceResult::new(vec![
                rmcp::model::ResourceContents::text(recipe.to_string(), request.uri)
                    .with_mime_type("application/json"),
            ])
            .into());
        }
        if request.uri != review_app::RESOURCE_URI {
            return Err(ErrorData::resource_not_found(
                "Unknown Quanta resource",
                None,
            ));
        }
        Ok(ReadResourceResult::new(vec![review_app::resource_contents()]).into())
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if request.name == studio::BRIEF {
            return studio::brief(&request, &context).await;
        }
        if request.name == studio::LOCATION {
            let path = context
                .meta
                .get("openai/resource")
                .and_then(|r| r.get("path"))
                .and_then(Value::as_str)
                .filter(|p| std::path::Path::new(p).is_absolute());
            return Ok(CallToolResult::structured(json!({"path":path})).into());
        }
        let tool = ToolCall::find(&request.name).ok_or_else(|| {
            ErrorData::new(
                ErrorCode::METHOD_NOT_FOUND,
                format!("Unknown Quanta tool {}", request.name),
                None,
            )
        })?;
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        let host_file = context
            .meta
            .get("openai/resource")
            .and_then(|r| r.get("path"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let slots = match tool {
            ToolCall::Command(Command::ReviewWait) => &self.review_waits,
            _ => &self.requests,
        };
        let Ok(request_slot) = Arc::clone(slots).try_acquire_owned() else {
            let error = quanta_core::Error::new("resource_limit", "The request queue is full")
                .retryable(true);
            return Ok(CallToolResult::structured_error(json!(ErrorEnvelope { error })).into());
        };
        let cancellation = context.ct.clone();
        let service = self
            .service
            .with_request_cancellation(move || cancellation.is_cancelled());
        let sessions = Arc::clone(&self.review_sessions);

        // A running command may finish persisting its result after the client disconnects.
        let result = tokio::task::spawn_blocking(move || {
            let _request_slot = request_slot;
            if matches!(tool, ToolCall::Studio(project::TOOL))
                && arguments["action"] == "import_file"
            {
                return project::import_host_file(host_file.as_deref(), &service).unwrap_or_else(
                    |error| CallToolResult::structured_error(json!(ErrorEnvelope { error })),
                );
            }
            let command = match tool {
                ToolCall::Command(command) => command,
                ToolCall::Studio(name) => {
                    return studio::call(name, arguments, &service, &sessions).unwrap_or_else(
                        |error| CallToolResult::structured_error(json!(ErrorEnvelope { error })),
                    );
                }
                ToolCall::App(tool) => {
                    return tool
                        .call(&service, &sessions, arguments)
                        .unwrap_or_else(|error| {
                            CallToolResult::structured_error(json!(ErrorEnvelope { error }))
                        });
                }
            };
            let review_document = (command == Command::ReviewCreate)
                .then(|| arguments.get("document")?.as_str().map(str::to_owned))
                .flatten();
            let review_source = arguments
                .get("linked_source")
                .and_then(Value::as_str)
                .map(std::path::PathBuf::from);
            match service.execute(command, arguments) {
                Ok(body) => {
                    let images: Vec<_> = [
                        "/preview",
                        "/aligned_previews/left",
                        "/aligned_previews/right",
                    ]
                    .into_iter()
                    .filter_map(|pointer| body.pointer(pointer))
                    .filter_map(inline_preview)
                    .collect();
                    let mut result = CallToolResult::structured(body);
                    result.content.extend(images);
                    if let Some(document) = review_document {
                        sessions.attach_created(&service, &document, review_source, &mut result);
                    }
                    result
                }
                Err(error) => {
                    let error = if matches!(command, Command::ReviewCreate | Command::ReviewLink) {
                        review_app::app_error(error)
                    } else {
                        error
                    };
                    CallToolResult::structured_error(json!(ErrorEnvelope { error }))
                }
            }
        })
        .await
        .map_err(|error| {
            ErrorData::internal_error(format!("Quanta worker failed: {error}"), None)
        })?;
        if matches!(tool, ToolCall::Command(Command::ReviewWait))
            && !context.ct.is_cancelled()
            && result
                .structured_content
                .as_ref()
                .and_then(|body| body.get("submission"))
                .is_some_and(|submission| !submission.is_null())
            && let Some(token) = context.meta.get_progress_token()
        {
            let _ = context
                .peer
                .notify_progress(
                    ProgressNotificationParam::new(token, 1.0)
                        .with_total(1.0)
                        .with_message("Review submitted"),
                )
                .await;
        }
        Ok(result.into())
    }
}

fn inline_preview(preview: &Value) -> Option<ContentBlock> {
    // Larger images remain available by their artifact path in structuredContent.
    const MAX_INLINE_BYTES: u64 = 1024 * 1024;
    let mime_type = preview.get("mime_type")?.as_str()?;
    if mime_type != "image/png" {
        return None;
    }
    let path = preview.get("path")?.as_str()?;
    let digest = preview.get("digest")?.as_str()?;
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_INLINE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_INLINE_BYTES as usize && quanta_core::sha256(&bytes) == digest)
        .then(|| ContentBlock::image(STANDARD.encode(bytes), mime_type))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = Quanta {
        service: Arc::new(Service::new()),
        requests: Arc::new(tokio::sync::Semaphore::new(MAX_ACTIVE_REQUESTS)),
        review_waits: Arc::new(tokio::sync::Semaphore::new(MAX_REVIEW_WAITS)),
        review_sessions: Arc::new(Sessions::default()),
    }
    .serve(stdio())
    .await?;
    if let QuitReason::JoinError(error) = server.waiting().await? {
        return Err(error.into());
    }
    Ok(())
}
