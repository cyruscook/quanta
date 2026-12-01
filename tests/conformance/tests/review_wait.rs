mod common;

use std::{fs, time::Duration};

use common::{McpProcess, ProcessEnvironment, Transport, open_chart};
use quanta_service::Command;
use serde_json::{Value, json};

#[tokio::test]
async fn cli_and_mcp_wait_for_the_same_review_submission() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("photo.quanta");
    let config = ProcessEnvironment::default();
    let opened = open_chart(Transport::Cli, &document, &config).await;
    let baseline = &opened["head"];
    let applied = Transport::Cli
        .call(
            Command::Apply,
            json!({
                "document": document, "base_revision": baseline,
                "edits": [{"action": "insert", "node": {
                    "id": "lift", "type": "exposure", "version": 1, "params": {"ev": 0.35},
                }}],
            }),
            &config,
        )
        .await
        .success();
    let candidate = &applied["revision"]["id"];
    let created = Transport::Mcp
        .call(
            Command::ReviewCreate,
            json!({
                "document": document, "title": "Exposure comparison",
                "items": [{"baseline_revision": baseline, "candidate_revision": candidate}],
            }),
            &config,
        )
        .await
        .success();
    let review_id = created["review"]["id"].as_str().unwrap();
    let pending = Transport::Cli
        .call(
            Command::ReviewWait,
            json!({"document": document, "review_id": review_id, "timeout_ms": 0}),
            &config,
        )
        .await
        .success();
    assert!(pending["submission"].is_null());
    assert_eq!(pending["review"], created["review"]);

    let request = json!({"document": document, "review_id": review_id, "timeout_ms": 4000});
    let cli_request = request.clone();
    let cli_wait = tokio::spawn(async move {
        Transport::Cli
            .call(
                Command::ReviewWait,
                cli_request,
                &ProcessEnvironment::default(),
            )
            .await
            .success()
    });
    let mut mcp = McpProcess::start(&config).await;
    mcp.send(json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {
            "name": "quanta_review_wait", "arguments": request,
            "_meta": {"progressToken": "exposure-feedback"},
        }
    }))
    .await;
    mcp.call(3, Command::ReviewRead, &json!({"document": document}))
        .await;
    let history = mcp.read().await;
    assert_eq!(history["id"], 3);
    assert_eq!(
        history["result"]["structuredContent"]["reviews"],
        json!([{"review": created["review"], "submission": null}])
    );
    assert!(!cli_wait.is_finished());

    let submission = json!({
        "version": 1,
        "project_id": created["project_id"],
        "review_id": review_id,
        "comments": [{
            "item_id": created["review"]["items"][0]["id"],
            "comment": "Try a slightly gentler lift.",
        }],
    });
    submit_feedback(&document, review_id, &submission);
    let event = mcp.read().await;
    assert_eq!(event["method"], "notifications/progress");
    assert_eq!(event["params"]["progressToken"], "exposure-feedback");
    assert_eq!(event["params"]["message"], "Review submitted");

    let reply = mcp.read().await;
    assert_eq!(reply["id"], 2);
    let feedback = &reply["result"]["structuredContent"];
    assert_eq!(feedback["review"], created["review"]);
    assert_eq!(feedback["submission"]["comments"], submission["comments"]);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), cli_wait)
            .await
            .unwrap()
            .unwrap(),
        *feedback
    );
    mcp.call(4, Command::ReviewRead, &json!({"document": document}))
        .await;
    let history = mcp.read().await;
    assert_eq!(history["id"], 4);
    assert_eq!(
        history["result"]["structuredContent"]["reviews"][0]["submission"],
        feedback["submission"]
    );
    mcp.kill().await;
}

fn submit_feedback(document: &std::path::Path, review_id: &str, submission: &Value) {
    let directory = document.join("review");
    fs::create_dir_all(&directory).unwrap();
    let temporary = directory.join("test-submission.tmp");
    fs::write(&temporary, serde_json::to_vec(submission).unwrap()).unwrap();
    fs::rename(
        temporary,
        directory.join(format!("feedback-{review_id}.json")),
    )
    .unwrap();
}
