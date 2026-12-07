//! The server binary over stdio, driven by an MCP client the way a host drives it.

use std::path::Path;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ClientCapabilities, ClientConfig,
    GetTaskParams, Implementation, ProtocolVersion, ReadResourceRequestParams, ResourceContents,
    TaskPayload,
};
use rmcp::service::RunningService;
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::{ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient, ServiceExt};
use serde_json::{json, Value};

/// A host on the current protocol that can elicit and run tasks. The server never elicits:
/// the overwrite rule is the same for every host.
#[derive(Clone)]
struct CurrentHost;

impl ClientHandler for CurrentHost {
    fn get_info(&self) -> ClientConfig {
        let mut info = ClientConfig::new(
            ClientCapabilities::builder()
                .enable_elicitation()
                .enable_tasks()
                .build(),
            Implementation::new("docx-stdio-test", "1"),
        );
        info.protocol_version = ProtocolVersion::V_2026_07_28;
        info
    }
}

/// A host on the 2025-11-25 handshake protocol with no optional capabilities.
#[derive(Clone)]
struct LegacyHost;

impl ClientHandler for LegacyHost {
    fn get_info(&self) -> ClientConfig {
        let mut info = ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("docx-legacy-test", "1"),
        );
        info.protocol_version = ProtocolVersion::V_2025_11_25;
        info
    }
}

fn server_command(root: &Path) -> TokioChildProcess {
    let command =
        tokio::process::Command::new(env!("CARGO_BIN_EXE_docx-mcp-server")).configure(|cmd| {
            cmd.env("DOCX_MCP_ROOTS", root).env("RUST_LOG", "off");
        });
    TokioChildProcess::new(command).expect("spawn the server")
}

/// Connect statelessly, with `server/discover` and per-request metadata.
async fn start_current(root: &Path) -> RunningService<RoleClient, CurrentHost> {
    CurrentHost
        .serve_with_lifecycle(
            server_command(root),
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .expect("connect to the server")
}

/// Connect with the `initialize` handshake.
async fn start_legacy(root: &Path) -> RunningService<RoleClient, LegacyHost> {
    LegacyHost
        .serve(server_command(root))
        .await
        .expect("connect to the server")
}

fn call(name: &str, arguments: Value) -> CallToolRequestParams {
    CallToolRequestParams::new(name.to_string())
        .with_arguments(arguments.as_object().expect("object arguments").clone())
}

async fn complete<H: ClientHandler>(
    client: &RunningService<RoleClient, H>,
    name: &str,
    arguments: Value,
) -> CallToolResult {
    match client.call_tool_once(call(name, arguments)).await.unwrap() {
        CallToolResponse::Complete(result) => result,
        other => panic!("{name}: expected a complete result, got {other:?}"),
    }
}

fn text_of(result: &CallToolResult) -> String {
    result
        .content
        .first()
        .and_then(|c| c.as_text())
        .map(|t| t.text.clone())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_host_creates_reads_saves_and_is_refused_over_stdio() {
    let root = tempfile::tempdir().unwrap();
    let client = start_current(root.path()).await;

    // initialize / discover: identity, capabilities and instructions.
    let info = client.peer_info().expect("server info");
    assert_eq!(info.protocol_version, ProtocolVersion::V_2026_07_28);
    assert!(info.capabilities.tools.is_some());
    assert!(info.capabilities.resources.is_some());
    assert!(info.capabilities.supports_tasks());
    assert!(info
        .instructions
        .as_deref()
        .unwrap_or("")
        .contains("DOCX_MCP_ROOTS"));

    // tools/list: every tool annotated, deterministic order, schemas present.
    let listed = client.list_tools(None).await.unwrap();
    assert_eq!(listed.tools.len(), 88);
    assert_eq!(listed.ttl_ms, Some(3_600_000));
    let names: Vec<&str> = listed.tools.iter().map(|t| t.name.as_ref()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "tools come back in name order");
    for tool in &listed.tools {
        let a = tool
            .annotations
            .as_ref()
            .unwrap_or_else(|| panic!("{} has no annotations", tool.name));
        assert!(
            a.read_only_hint.is_some()
                && a.destructive_hint.is_some()
                && a.idempotent_hint.is_some()
                && a.open_world_hint == Some(false),
            "{} has incomplete annotations",
            tool.name
        );
        assert!(tool.title.is_some(), "{} has no title", tool.name);
        assert_eq!(tool.input_schema.get("type"), Some(&json!("object")));
    }
    let tool = |name: &str| listed.tools.iter().find(|t| t.name == name).unwrap();
    let hints = |name: &str| tool(name).annotations.clone().unwrap();
    assert_eq!(hints("read_paragraphs").read_only_hint, Some(true));
    assert_eq!(hints("save_document").destructive_hint, Some(true));
    assert_eq!(hints("insert_paragraph").destructive_hint, Some(false));
    assert_eq!(hints("delete_content").idempotent_hint, Some(false));
    let schema = tool("read_paragraphs")
        .output_schema
        .clone()
        .expect("output schema");
    assert_eq!(
        schema["required"],
        json!(["total", "offset", "count", "paragraphs"])
    );
    assert!(tool("save_document").input_schema["properties"]["overwrite"].is_object());

    // A write, a read, and structured content.
    let created = complete(&client, "create_document", json!({})).await;
    assert_eq!(created.is_error, Some(false));
    let handle = created.structured_content.as_ref().unwrap()["handle"]
        .as_str()
        .unwrap()
        .to_string();
    let inserted = complete(
        &client,
        "insert_paragraph",
        json!({"document_handle": handle, "index": 0, "text": "Hello over stdio", "style": "Heading1"}),
    )
    .await;
    assert_eq!(inserted.is_error, Some(false), "{}", text_of(&inserted));
    let read = complete(
        &client,
        "read_paragraphs",
        json!({"document_handle": handle}),
    )
    .await;
    let read = read.structured_content.expect("structured read");
    assert_eq!(read["total"], 1);
    assert_eq!(read["paragraphs"][0]["text"], "Hello over stdio");

    let saved = complete(
        &client,
        "save_document",
        json!({"document_handle": handle, "output_path": "hello.docx"}),
    )
    .await;
    assert_eq!(saved.is_error, Some(false), "{}", text_of(&saved));
    assert!(root.path().join("hello.docx").is_file());
    // Saving again over its own file needs no flag.
    let again = complete(
        &client,
        "save_document",
        json!({"document_handle": handle, "output_path": "hello.docx"}),
    )
    .await;
    assert_eq!(again.is_error, Some(false), "{}", text_of(&again));

    // Errors the model can act on come back as isError results.
    let unknown = complete(
        &client,
        "describe_document",
        json!({"document_handle": "nope"}),
    )
    .await;
    assert_eq!(unknown.is_error, Some(true));
    assert!(unknown.structured_content.is_none());
    assert!(
        text_of(&unknown).contains("no open document"),
        "{}",
        text_of(&unknown)
    );
    let escape = complete(
        &client,
        "save_document",
        json!({"document_handle": handle, "output_path": "../escape.docx"}),
    )
    .await;
    assert_eq!(escape.is_error, Some(true));
    assert!(text_of(&escape).contains("outside"), "{}", text_of(&escape));
    let not_docx = complete(
        &client,
        "save_document",
        json!({"document_handle": handle, "output_path": "notes.txt"}),
    )
    .await;
    assert_eq!(not_docx.is_error, Some(true));
    let bad_args = complete(
        &client,
        "insert_paragraph",
        json!({"document_handle": handle}),
    )
    .await;
    assert_eq!(
        bad_args.is_error,
        Some(true),
        "missing arguments are a tool error"
    );
    assert!(client
        .call_tool_once(call("no_such_tool", json!({})))
        .await
        .is_err());

    // Resources: the template catalog and views of the open document.
    let resources = client.list_resources(None).await.unwrap();
    assert_eq!(resources.resources.len(), 1);
    assert_eq!(resources.resources[0].uri, "docx://templates");
    let templates = client.list_resource_templates(None).await.unwrap();
    assert_eq!(templates.resource_templates.len(), 4);
    let text = client
        .read_resource(ReadResourceRequestParams::new(format!(
            "docx://documents/{handle}/text"
        )))
        .await
        .unwrap();
    match &text.contents[0] {
        ResourceContents::TextResourceContents { text, .. } => {
            assert!(text.contains("Hello over stdio"));
        }
        other => panic!("expected text, got {other:?}"),
    }
    let catalog = client
        .read_resource(ReadResourceRequestParams::new("docx://templates"))
        .await
        .unwrap();
    assert!(!catalog.contents.is_empty());
    assert!(client
        .read_resource(ReadResourceRequestParams::new("docx://documents/nope/text"))
        .await
        .is_err());

    // A whole-page render runs as a task for a host that supports tasks.
    let response = client
        .call_tool_once(call(
            "render_page",
            json!({"document_handle": handle, "page_index": 0, "dpi": 36, "output_path": "page.png"}),
        ))
        .await
        .unwrap();
    let CallToolResponse::Task(created) = response else {
        panic!("render_page should run as a task, got {response:?}");
    };
    loop {
        let task = client
            .peer()
            .get_task(GetTaskParams::new(created.task.task_id.clone()))
            .await
            .unwrap()
            .task;
        if task.status().is_terminal() {
            assert!(
                matches!(task.payload, TaskPayload::Completed { .. }),
                "{task:?}"
            );
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(root.path().join("page.png").is_file());

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_host_that_can_elicit_replaces_a_foreign_file_with_the_overwrite_flag() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("theirs.docx"), b"not ours").unwrap();
    let client = start_current(root.path()).await;
    let created = complete(&client, "create_document", json!({})).await;
    let handle = created.structured_content.unwrap()["handle"]
        .as_str()
        .unwrap()
        .to_string();

    // No flag: refused outright, with no input request, and nothing is written.
    let response = client
        .call_tool_once(call(
            "save_document",
            json!({"document_handle": handle, "output_path": "theirs.docx"}),
        ))
        .await
        .unwrap();
    let CallToolResponse::Complete(refused) = response else {
        panic!("expected a complete result, got {response:?}");
    };
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text_of(&refused).contains("overwrite: true"),
        "{}",
        text_of(&refused)
    );
    assert_eq!(
        std::fs::read(root.path().join("theirs.docx")).unwrap(),
        b"not ours"
    );

    // overwrite: true is enough, whatever the client can elicit.
    let saved = complete(
        &client,
        "save_document",
        json!({"document_handle": handle, "output_path": "theirs.docx", "overwrite": true}),
    )
    .await;
    assert_eq!(saved.is_error, Some(false), "{}", text_of(&saved));
    assert_eq!(saved.structured_content.unwrap()["replaced_existing"], true);
    assert_ne!(
        std::fs::read(root.path().join("theirs.docx")).unwrap(),
        b"not ours"
    );

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_document_may_replace_only_the_files_it_opened_or_wrote() {
    let root = tempfile::tempdir().unwrap();
    let client = start_legacy(root.path()).await;
    let handle_of = |result: CallToolResult| {
        result.structured_content.unwrap()["handle"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = handle_of(complete(&client, "create_document", json!({})).await);
    let second = handle_of(complete(&client, "create_document", json!({})).await);
    let save = |handle: &str, overwrite: Option<bool>| {
        let mut arguments = json!({"document_handle": handle, "output_path": "shared.docx"});
        if let Some(overwrite) = overwrite {
            arguments["overwrite"] = json!(overwrite);
        }
        arguments
    };

    let written = complete(&client, "save_document", save(&first, None)).await;
    assert_eq!(
        written.structured_content.unwrap()["replaced_existing"],
        false
    );
    // The same document saves over its own file again without the flag.
    let again = complete(&client, "save_document", save(&first, None)).await;
    assert_eq!(again.is_error, Some(false), "{}", text_of(&again));
    assert_eq!(again.structured_content.unwrap()["replaced_existing"], true);
    // Another document did not write it: it needs the flag.
    let refused = complete(&client, "save_document", save(&second, None)).await;
    assert_eq!(refused.is_error, Some(true));
    let forced = complete(&client, "save_document", save(&second, Some(true))).await;
    assert_eq!(forced.is_error, Some(false), "{}", text_of(&forced));
    // A document opened from the file may save over it.
    let opened = handle_of(
        complete(
            &client,
            "open_document",
            json!({"file_path": "shared.docx"}),
        )
        .await,
    );
    let resaved = complete(&client, "save_document", save(&opened, None)).await;
    assert_eq!(resaved.is_error, Some(false), "{}", text_of(&resaved));
    // A PNG the first document did not render is someone else's too.
    std::fs::write(root.path().join("page.png"), b"not ours").unwrap();
    let render = complete(
        &client,
        "render_page",
        json!({"document_handle": first, "page_index": 0, "output_path": "page.png"}),
    )
    .await;
    assert_eq!(render.is_error, Some(true));

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn started_in_the_file_system_root_without_roots_file_access_is_disabled() {
    let command =
        tokio::process::Command::new(env!("CARGO_BIN_EXE_docx-mcp-server")).configure(|cmd| {
            cmd.current_dir("/")
                .env_remove("DOCX_MCP_ROOTS")
                .env("RUST_LOG", "off");
        });
    let client = LegacyHost
        .serve(TokioChildProcess::new(command).expect("spawn the server"))
        .await
        .expect("connect to the server");
    let created = complete(&client, "create_document", json!({})).await;
    let handle = created.structured_content.unwrap()["handle"]
        .as_str()
        .unwrap()
        .to_string();
    let outside = std::env::temp_dir().join(format!("docx-x1-{}.docx", std::process::id()));
    let refused = complete(
        &client,
        "save_document",
        json!({"document_handle": handle, "output_path": outside.display().to_string()}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text_of(&refused).contains("file access is disabled"),
        "{}",
        text_of(&refused)
    );
    assert!(!outside.exists());
    let read = complete(&client, "open_document", json!({"file_path": "/etc/hosts"})).await;
    assert!(
        text_of(&read).contains("file access is disabled"),
        "{}",
        text_of(&read)
    );

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_legacy_host_needs_the_overwrite_flag() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("theirs.pdf"), b"not ours").unwrap();
    let client = start_legacy(root.path()).await;
    let info = client.peer_info().expect("server info");
    let identity = info.server_info.clone().expect("server identity");
    assert_eq!(identity.name, "docx-mcp-server");
    assert_eq!(identity.version, env!("CARGO_PKG_VERSION"));
    assert!(identity.title.is_some());
    assert!(info.instructions.is_some());
    assert_eq!(client.list_tools(None).await.unwrap().tools.len(), 88);
    let created = complete(&client, "create_document", json!({})).await;
    let handle = created.structured_content.unwrap()["handle"]
        .as_str()
        .unwrap()
        .to_string();

    let refused = complete(
        &client,
        "save_pdf",
        json!({"document_handle": handle, "output_path": "theirs.pdf"}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text_of(&refused).contains("overwrite"),
        "{}",
        text_of(&refused)
    );

    // With the flag the legacy host may replace it.
    let rendered = complete(
        &client,
        "save_pdf",
        json!({"document_handle": handle, "output_path": "theirs.pdf", "overwrite": true}),
    )
    .await;
    assert_eq!(rendered.is_error, Some(false), "{}", text_of(&rendered));
    assert!(std::fs::read(root.path().join("theirs.pdf"))
        .unwrap()
        .starts_with(b"%PDF"));

    client.cancel().await.unwrap();
}
