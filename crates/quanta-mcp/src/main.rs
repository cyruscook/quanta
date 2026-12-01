use std::{fs::File, io::Read, sync::Arc};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use quanta_service::{Command, ErrorEnvelope, Service};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorCode,
        Implementation, ListToolsResult, PaginatedRequestParams, ProgressNotificationParam,
        ServerCapabilities, ServerConfig, Tool,
    },
    service::{QuitReason, RequestContext},
    transport::stdio,
};
use serde_json::{Value, json};

const MAX_ACTIVE_REQUESTS: usize = 20;
const MAX_REVIEW_WAITS: usize = 8;

struct Quanta {
    service: Arc<Service>,
    requests: Arc<tokio::sync::Semaphore>,
    review_waits: Arc<tokio::sync::Semaphore>,
}

impl ServerHandler for Quanta {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("quanta-mcp", env!("CARGO_PKG_VERSION")))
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
                    Tool::new(
                        command.mcp_name(),
                        command.description(),
                        command.input_schema(),
                    )
                    .with_raw_output_schema(command.output_schema().into())
                })
                .collect(),
        ))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let command = Command::ALL
            .into_iter()
            .find(|command| command.mcp_name() == request.name)
            .ok_or_else(|| {
                ErrorData::new(
                    ErrorCode::METHOD_NOT_FOUND,
                    format!("Unknown Quanta tool {}", request.name),
                    None,
                )
            })?;
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        let slots = match command {
            Command::ReviewWait => &self.review_waits,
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

        // A running command may finish persisting its result after the client disconnects.
        let result = tokio::task::spawn_blocking(move || {
            let _request_slot = request_slot;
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
                    result
                }
                Err(error) => CallToolResult::structured_error(json!(ErrorEnvelope { error })),
            }
        })
        .await
        .map_err(|error| {
            ErrorData::internal_error(format!("Quanta worker failed: {error}"), None)
        })?;
        if command == Command::ReviewWait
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
    }
    .serve(stdio())
    .await?;
    if let QuitReason::JoinError(error) = server.waiting().await? {
        return Err(error.into());
    }
    Ok(())
}
