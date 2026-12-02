use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock},
};

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use quanta_core::{Error, Result};
use quanta_service::{
    Command, ReviewAppAccess, ReviewAppLaunch, ReviewAppOpenRequest, ReviewAppPreviewInfo,
    ReviewAppPreviewRequest, ReviewAppSubmitRequest, ReviewAppSubmitResult, Service,
    portable::parse_request,
};
use rmcp::model::{
    CallToolResult, ContentBlock, JsonObject, MetaObject, Resource, ResourceContents, Tool,
};
use serde_json::{Value, json};

pub const UI_EXTENSION: &str = "io.modelcontextprotocol/ui";
pub const RESOURCE_URI: &str = "ui://quanta/review.html";
pub const RESOURCE_MIME: &str = "text/html;profile=mcp-app";
const MAX_SESSIONS: usize = 128;

#[derive(Clone, Copy)]
pub enum AppTool {
    Open,
    Preview,
    Submit,
}

impl AppTool {
    pub const ALL: [Self; 3] = [Self::Open, Self::Preview, Self::Submit];

    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "quanta_review_app_open",
            Self::Preview => "quanta_review_app_preview",
            Self::Submit => "quanta_review_app_submit",
        }
    }

    pub fn definition(self) -> Tool {
        let description = match self {
            Self::Open => {
                "Open an existing Quanta photo review and return its Viewer fallback link."
            }
            Self::Preview => {
                "Load the baseline and candidate images for one item in the open review."
            }
            Self::Submit => "Submit the reviewer's ordered feedback for the open review.",
        };
        let tool = Tool::new(self.name(), description, JsonObject::new());
        match self {
            Self::Open => tool
                .with_input_schema::<ReviewAppOpenRequest>()
                .with_raw_output_schema(Command::ReviewCreate.output_schema().into())
                .with_meta(launch_tool_meta()),
            Self::Preview => tool
                .with_input_schema::<ReviewAppPreviewRequest>()
                .with_output_schema::<ReviewAppPreviewInfo>()
                .with_meta(app_only()),
            Self::Submit => tool
                .with_input_schema::<ReviewAppSubmitRequest>()
                .with_output_schema::<ReviewAppSubmitResult>()
                .with_meta(app_only()),
        }
    }

    pub fn call(
        self,
        service: &Service,
        sessions: &Sessions,
        arguments: Value,
    ) -> Result<CallToolResult> {
        match self {
            Self::Open => {
                let launch = service.review_app_open(parse_request(arguments)?)?;
                let body = json!(launch.body);
                Ok(CallToolResult::structured(body).with_meta(sessions.launch_meta(launch).ok()))
            }
            Self::Preview => {
                let request: ReviewAppPreviewRequest = parse_request(arguments)?;
                let access = sessions.access(&request.token)?;
                let (info, images) = service
                    .review_app_preview(&access, &request.item_id)
                    .map_err(preview_error)?;
                let mut result = CallToolResult::success(
                    images
                        .into_iter()
                        .map(|image| {
                            ContentBlock::image(STANDARD.encode(image.bytes), image.mime_type)
                        })
                        .collect(),
                );
                result.structured_content = Some(json!(info));
                Ok(result)
            }
            Self::Submit => {
                let request: ReviewAppSubmitRequest = parse_request(arguments)?;
                let access = sessions.access(&request.token)?;
                let result = access.submit(request.comments).map_err(submit_error)?;
                let mut response =
                    CallToolResult::success(vec![ContentBlock::text("Review feedback submitted.")]);
                response.structured_content = Some(json!(result));
                Ok(response)
            }
        }
    }
}

pub fn launch_tool_meta() -> MetaObject {
    meta(json!({"ui": {"resourceUri": RESOURCE_URI, "visibility": ["model"]}}))
}

pub fn model_tool_meta() -> MetaObject {
    meta(json!({"ui": {"visibility": ["model"]}}))
}

fn app_only() -> MetaObject {
    meta(json!({"ui": {"visibility": ["app"]}}))
}

pub fn resource() -> Resource {
    Resource::new(RESOURCE_URI, "quanta-review")
        .with_title("Quanta Photo Review")
        .with_description("Compare Quanta revisions and submit review feedback.")
        .with_mime_type(RESOURCE_MIME)
        .with_meta(resource_meta())
}

pub fn resource_contents() -> ResourceContents {
    ResourceContents::text(bundled_html(), RESOURCE_URI)
        .with_mime_type(RESOURCE_MIME)
        .with_meta(resource_meta())
}

fn resource_meta() -> MetaObject {
    meta(json!({
        "ui": {"csp": {"connectDomains": [], "resourceDomains": [], "frameDomains": []}},
        "openai/ui": {"availableDisplayModes": ["inline", "fullscreen"], "preferredDisplayMode": "fullscreen"},
    }))
}

fn bundled_html() -> &'static str {
    const HTML: &str = include_str!("../../../viewer/mcp/index.html");
    const STYLE: &str = include_str!("../../../viewer/mcp/app.css");
    const WORDMARK: &[u8] = include_bytes!("../../../viewer/site/assets/Quanta-Wordmark.svg");
    const WORDMARK_DARK: &[u8] =
        include_bytes!("../../../viewer/site/assets/Quanta-Wordmark-Dark.svg");
    const BRIDGE: &str = include_str!("../../../viewer/mcp/bridge.js");
    const MODEL: &str = include_str!("../../../viewer/mcp/review-model.js");
    const APP: &str = include_str!("../../../viewer/mcp/app.js");
    static BUNDLE: OnceLock<String> = OnceLock::new();
    BUNDLE.get_or_init(|| {
        // Inline assets for hosts that load the app as an isolated HTML resource.
        let app = APP
            .lines()
            .filter(|line| {
                !(line.starts_with("import ") && line.ends_with("from \"./review-model.js\";"))
            })
            .collect::<Vec<_>>()
            .join("\n");
        let style = STYLE
            .replace(
                "../site/assets/Quanta-Wordmark.svg",
                &format!("data:image/svg+xml;base64,{}", STANDARD.encode(WORDMARK)),
            )
            .replace(
                "../site/assets/Quanta-Wordmark-Dark.svg",
                &format!(
                    "data:image/svg+xml;base64,{}",
                    STANDARD.encode(WORDMARK_DARK)
                ),
            );
        HTML.replace(
            "<link rel=\"stylesheet\" href=\"./app.css\">",
            &format!("<style>\n{style}\n</style>"),
        )
        .replace(
            "<script src=\"./bridge.js\"></script>",
            &format!("<script>\n{BRIDGE}\n</script>"),
        )
        .replace(
            "<script type=\"module\" src=\"./app.js\"></script>",
            &format!("<script type=\"module\">\n{MODEL}\n{app}\n</script>"),
        )
    })
}

#[derive(Default)]
pub struct Sessions(Mutex<VecDeque<(String, Arc<ReviewAppAccess>)>>);

impl Sessions {
    pub fn attach_created(&self, service: &Service, document: &str, result: &mut CallToolResult) {
        let Some(body) = &result.structured_content else {
            return;
        };
        let Some(review_id) = body.pointer("/review/id").and_then(Value::as_str) else {
            return;
        };
        let Ok(launch) = service.review_app_open(ReviewAppOpenRequest {
            document: document.into(),
            review_id: review_id.to_owned(),
            linked_source: None,
        }) else {
            return;
        };
        if body.get("project_id").and_then(Value::as_str) == Some(&launch.body.project_id)
            && body.get("review") == Some(&json!(launch.body.review))
        {
            result.meta = self.launch_meta(launch).ok();
        }
    }

    fn launch_meta(&self, launch: ReviewAppLaunch) -> Result<MetaObject> {
        let mut entropy = [0; 32];
        getrandom::fill(&mut entropy).map_err(|_| unavailable_session())?;
        let token = URL_SAFE_NO_PAD.encode(entropy);
        let mut sessions = self.0.lock().map_err(|_| unavailable_session())?;
        if sessions.len() == MAX_SESSIONS {
            sessions.pop_front();
        }
        sessions.push_back((token.clone(), Arc::new(launch.access)));
        Ok(meta(json!({
            "quanta/reviewToken": token,
            "quanta/reviewSubmission": launch.submission,
            "quanta/reviewLabels": launch.labels,
        })))
    }

    fn access(&self, token: &str) -> Result<Arc<ReviewAppAccess>> {
        let mut sessions = self.0.lock().map_err(|_| unavailable_session())?;
        let Some(index) = sessions.iter().position(|(key, _)| key == token) else {
            return Err(unavailable_session());
        };
        let entry = sessions.remove(index).expect("session index was found");
        let access = Arc::clone(&entry.1);
        sessions.push_back(entry);
        Ok(access)
    }
}

fn unavailable_session() -> Error {
    Error::new(
        "review_session_expired",
        "This review session is unavailable. Reopen the review.",
    )
}

fn preview_error(error: Error) -> Error {
    match error.code.as_str() {
        "invalid_request" if error.field.as_deref() == Some("item_id") => app_error(error),
        "review_unavailable" | "preview_too_large" | "invalid_review_submission" => {
            app_error(error)
        }
        "source_unavailable" => Error::new(
            "source_unavailable",
            "The original photo is unavailable. Reopen the review with the linked original or use Quanta Viewer.",
        ),
        "cancelled" => app_error(error),
        _ => Error::new(
            "review_preview_failed",
            "Could not render this comparison. Try again or open it in Quanta Viewer.",
        )
        .retryable(error.retryable),
    }
}

fn submit_error(error: Error) -> Error {
    match error.code.as_str() {
        "review_unavailable" | "invalid_review_submission" | "review_submission_pending" => {
            app_error(error)
        }
        _ => Error::new(
            "review_submit_failed",
            "Could not save feedback to the project. Try again or open it in Quanta Viewer.",
        )
        .retryable(error.retryable),
    }
}

fn app_error(mut error: Error) -> Error {
    error.details.clear();
    error
}

fn meta(value: Value) -> MetaObject {
    MetaObject(value.as_object().expect("MCP metadata object").clone())
}
