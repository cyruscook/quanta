use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use quanta_store::Store;

use crate::{Result, ReviewLinkRequest, ReviewLinkResult, Service};

const VIEWER: &str = "https://cyruscook.github.io/quanta/";

impl Service {
    pub fn review_link(&self, request: ReviewLinkRequest) -> Result<ReviewLinkResult> {
        let store = Store::open(&request.document)?;
        let project_id = store.review_link_identity(request.revision.as_deref())?;
        let project_name = store
            .root()
            .file_name()
            .filter(|name| name.len() <= 1024)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Quanta project".to_owned());
        let encoded_name = utf8_percent_encode(&project_name, NON_ALPHANUMERIC);
        let mut fragment = format!("#review?project={project_id}&name={encoded_name}");
        if let Some(revision) = &request.revision {
            fragment.push_str("&revision=");
            fragment.push_str(revision);
        }
        Ok(ReviewLinkResult {
            url: format!("{VIEWER}{fragment}"),
            fragment,
            project_name,
            project_id,
            revision: request.revision,
        })
    }
}
