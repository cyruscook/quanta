mod common;

use common::{CLI, MCP, ProcessEnvironment};
use quanta_service::Command;
use rmcp::{ServiceExt, transport::TokioChildProcess};
use serde_json::Value;
use std::{fs, path::Path};
use tokio::process::Command as Process;

#[tokio::test]
async fn cli_and_mcp_match_the_published_v2_schemas() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/v2/commands.json");
    let expected: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let output = Process::new(CLI).arg("--schemas").output().await.unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let cli: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(cli["contract_version"], 2);
    assert!(
        cli == expected,
        "the CLI schema changed against the published contract"
    );
    assert!(
        Command::catalog() == expected,
        "the service schema changed against the published contract"
    );
    assert!(cli["error_schema"]["properties"].get("error").is_some());

    let config = ProcessEnvironment::default();
    let mcp = ().serve(TokioChildProcess::new(config.command(MCP)).unwrap()).await.unwrap();
    let tools = mcp.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), Command::ALL.len());
    for command in Command::ALL {
        let entry = &expected["commands"][command.name()];
        let name = entry["mcp_tool"].as_str().unwrap();
        let tool = tools
            .iter()
            .find(|tool| tool.name == name)
            .unwrap_or_else(|| panic!("missing tool {name}"));
        assert_eq!(entry["description"].as_str(), tool.description.as_deref());
        assert_eq!(
            *tool.input_schema,
            *entry["input_schema"].as_object().unwrap()
        );
        assert_eq!(tool.input_schema["type"], "object");
        assert!(tool.input_schema["properties"].get("document").is_some());
        assert_eq!(tool.input_schema["additionalProperties"], false);
        let output_schema = tool
            .output_schema
            .as_deref()
            .expect("advertise an output schema");
        assert_eq!(output_schema, entry["output_schema"].as_object().unwrap());
        assert_eq!(output_schema["type"], "object");
    }
    mcp.cancel().await.unwrap();
}
