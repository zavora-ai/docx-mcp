//! The MCP protocol surface: server identity, tools, resources, tasks, and
//! confirmation before a file the server does not own is replaced.

use std::sync::OnceLock;
use std::time::Duration;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, CancelTaskParams,
    ContentBlock, CreateTaskResult, ElicitRequest, ElicitRequestParams, ElicitationSchema,
    GetTaskParams, GetTaskResult, Implementation, InputRequest, InputRequests, InputRequiredResult,
    ListResourceTemplatesResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
    ProtocolVersion, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult,
    RequestStateCodec, Resource, ResourceContents, ResourceTemplate, SealOptions,
    ServerCapabilities, ServerConfig, Tool, UpdateTaskParams,
};
use rmcp::service::RequestContext;
use rmcp::task_manager::{TaskExit, TaskOptions};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::catalog::{self, UNSTRUCTURED_TOOLS};
use crate::policy::OutputKind;
use crate::DocxServer;

/// How long clients may cache the tool, resource and template lists, which
/// change only with the binary.
const CATALOG_TTL_MS: u64 = 60 * 60 * 1000;
/// How long a finished task's result stays available.
const TASK_TTL_MS: u64 = 15 * 60 * 1000;
/// The input request id of an overwrite confirmation.
const CONFIRM_OVERWRITE: &str = "confirm_overwrite";

const INSTRUCTIONS: &str = "\
Word (.docx) documents held in memory and addressed by handle. Start with create_document \
(blank, a kdp:* book format, or a business:* template; list_templates describes the templates), \
create_novel, or open_document, and pass the returned handle as document_handle. Finish with \
save_document or save_pdf; nothing reaches disk before that. A handle lasts until close_document \
or until the server exits, and the number of open documents is limited (DOCX_MCP_MAX_DOCUMENTS).

Positions: `index` on insert_*, add_table, add_toc, add_section_break, add_page_background, \
delete_content, update_paragraph_text and set_paragraph_runs counts paragraphs and tables together \
(describe_document's content_elements is the end; editable_html's data-p uses the same count). \
read_paragraph, set_paragraph_style, set_paragraph_format and every `paragraph_index` count \
paragraphs only.

Files: paths are confined to the server's allowed directories (DOCX_MCP_ROOTS, default the \
working directory); a relative path resolves against the first. Replacing an existing file the \
server did not open or write needs overwrite: true, or the user's confirmation on clients that \
support elicitation.

Read-only views of an open document are resources: docx://documents/{handle} (summary), \
docx://documents/{handle}/text, /markdown and /outline; docx://templates is the template catalog.";

fn router() -> &'static ToolRouter<DocxServer> {
    static ROUTER: OnceLock<ToolRouter<DocxServer>> = OnceLock::new();
    ROUTER.get_or_init(DocxServer::tool_router)
}

/// Seals overwrite confirmations so a client cannot forge one. The key lives
/// only as long as the process, which is as long as any confirmation may.
fn confirmation_codec() -> &'static RequestStateCodec {
    static CODEC: OnceLock<RequestStateCodec> = OnceLock::new();
    CODEC.get_or_init(|| {
        let key = [
            *uuid::Uuid::new_v4().as_bytes(),
            *uuid::Uuid::new_v4().as_bytes(),
        ]
        .concat();
        RequestStateCodec::try_new(key).expect("a 32-byte key meets the minimum length")
    })
}

/// What a sealed overwrite confirmation is bound to.
#[derive(Debug, Serialize, Deserialize)]
struct OverwriteConfirmation {
    tool: String,
    document_handle: String,
    path: String,
}

/// Turn a tool's JSON text into an MCP result: an object with an `error` key
/// (or `"status": "error"`) becomes an `isError` result; any other object is
/// also returned as `structuredContent`.
pub(crate) fn normalize(name: &str, response: CallToolResponse) -> CallToolResponse {
    let CallToolResponse::Complete(mut result) = response else {
        return response;
    };
    if result.is_error == Some(true) || result.structured_content.is_some() {
        return CallToolResponse::Complete(result);
    }
    let parsed = result
        .content
        .first()
        .and_then(ContentBlock::as_text)
        .and_then(|text| serde_json::from_str::<Value>(&text.text).ok());
    if let Some(Value::Object(object)) = parsed {
        let failed = object.get("error").is_some_and(|e| !e.is_null())
            || object.get("status").and_then(Value::as_str) == Some("error");
        if failed {
            result.is_error = Some(true);
        } else {
            result.is_error = Some(false);
            if !UNSTRUCTURED_TOOLS.contains(&name) {
                result.structured_content = Some(Value::Object(object));
            }
        }
    }
    CallToolResponse::Complete(result)
}

/// Whether the client takes multi-round-trip input requests with form elicitation.
fn can_confirm(context: &RequestContext<RoleServer>) -> bool {
    let current = context
        .protocol_version()
        .is_some_and(|v| v.as_str() >= ProtocolVersion::V_2026_07_28.as_str());
    let elicits_forms = context
        .client_capabilities()
        .and_then(|caps| caps.elicitation)
        .is_some_and(|e| e.form.is_some() || e.url.is_none());
    current && elicits_forms
}

impl DocxServer {
    /// Ask the user before a write replaces a file this server does not own.
    ///
    /// Returns the `input_required` response for the first round. On the retry,
    /// a sealed, accepted confirmation sets `overwrite` on the call; a declined
    /// one ends it. Clients that cannot elicit fall through to the tool, which
    /// requires `overwrite: true`.
    async fn confirm_overwrite(
        &self,
        request: &mut CallToolRequestParams,
        context: &RequestContext<RoleServer>,
    ) -> Result<Option<CallToolResponse>, ErrorData> {
        let kind = match request.name.as_ref() {
            "save_document" => OutputKind::Docx,
            "save_pdf" => OutputKind::Pdf,
            "render_page" => OutputKind::Png,
            _ => return Ok(None),
        };
        let Some(arguments) = request.arguments.as_ref() else {
            return Ok(None);
        };
        let text = |key: &str| {
            arguments
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let (Some(output_path), Some(handle)) = (text("output_path"), text("document_handle"))
        else {
            return Ok(None);
        };
        // A path the policy refuses is reported by the tool itself.
        let Ok(target) = self.policy.resolve_output(&output_path, kind) else {
            return Ok(None);
        };
        if !target.exists() || self.store().lock().await.is_own(&target) || !can_confirm(context) {
            return Ok(None);
        }

        let confirmation = OverwriteConfirmation {
            tool: request.name.to_string(),
            document_handle: handle,
            path: target.display().to_string(),
        };
        let binding = serde_json::to_vec(&confirmation)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;

        if let Some(sealed) = request.request_state.as_deref() {
            confirmation_codec()
                .open_json_with::<OverwriteConfirmation>(sealed, &binding)
                .map_err(|e| {
                    ErrorData::invalid_params(
                        format!("the overwrite confirmation does not match this call: {e}"),
                        None,
                    )
                })?;
            let accepted = request
                .input_responses
                .as_ref()
                .and_then(|responses| responses.get(CONFIRM_OVERWRITE))
                .and_then(|response| response.get("action"))
                .and_then(Value::as_str)
                == Some("accept");
            if !accepted {
                return Ok(Some(
                    CallToolResult::error(vec![ContentBlock::text(format!(
                        "The user did not allow replacing '{}'. Choose another output_path.",
                        confirmation.path
                    ))])
                    .into(),
                ));
            }
            if let Some(arguments) = request.arguments.as_mut() {
                arguments.insert("overwrite".to_string(), Value::Bool(true));
            }
            return Ok(None);
        }

        let sealed = confirmation_codec()
            .seal_json_with(
                &confirmation,
                &SealOptions::new()
                    .associated_data(&binding)
                    .ttl(Duration::from_secs(300)),
            )
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        let requested_schema: ElicitationSchema =
            serde_json::from_value(json!({"type": "object", "properties": {}}))
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        let mut input_requests = InputRequests::new();
        input_requests.insert(
            CONFIRM_OVERWRITE.to_string(),
            InputRequest::Elicitation(ElicitRequest::new(
                ElicitRequestParams::FormElicitationParams {
                    meta: None,
                    message: format!(
                        "Replace the existing file '{}'? This server did not create it.",
                        confirmation.path
                    ),
                    requested_schema,
                },
            )),
        );
        Ok(Some(
            InputRequiredResult::new(Some(input_requests), Some(sealed)).into(),
        ))
    }

    async fn read_document_resource(&self, uri: &str) -> Result<ReadResourceResult, ErrorData> {
        let not_found = || {
            ErrorData::resource_not_found(
                format!("no resource at '{uri}'; see resources/templates/list"),
                None,
            )
        };
        let rest = uri
            .strip_prefix("docx://documents/")
            .ok_or_else(not_found)?;
        let (handle, view) = rest.split_once('/').unwrap_or((rest, ""));
        let mut store = self.store().lock().await;
        let source = store.source(handle).map(|p| p.display().to_string());
        let doc = store.get_mut(handle).ok_or_else(|| {
            ErrorData::resource_not_found(format!("no open document has handle '{handle}'"), None)
        })?;
        let contents = match view {
            "" => ResourceContents::text(
                json!({
                    "handle": handle,
                    "path": source,
                    "title": doc.title(),
                    "author": doc.author(),
                    "paragraphs": doc.paragraph_count(),
                    "tables": doc.table_count(),
                    "content_elements": doc.content_count(),
                    "word_count": doc.word_count(),
                })
                .to_string(),
                uri,
            )
            .with_mime_type("application/json"),
            "text" => ResourceContents::text(doc.to_plain_text(), uri),
            "markdown" => {
                ResourceContents::text(doc.to_markdown(), uri).with_mime_type("text/markdown")
            }
            "outline" => {
                let outline: Vec<Value> = doc
                    .document_outline()
                    .iter()
                    .map(|node| json!({"level": node.level, "text": node.text}))
                    .collect();
                ResourceContents::text(json!({"outline": outline}).to_string(), uri)
                    .with_mime_type("application/json")
            }
            _ => return Err(not_found()),
        };
        // An open document changes with every edit, so a read is never fresh.
        Ok(ReadResourceResult::new(vec![contents])
            .with_ttl_ms(0)
            .with_cache_scope(CacheScope::Private))
    }
}

impl ServerHandler for DocxServer {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_resources()
            .enable_tools()
            .enable_tasks()
            .build();
        ServerConfig::new(capabilities)
            .with_server_info(
                Implementation::new("docx-mcp-server", env!("CARGO_PKG_VERSION"))
                    .with_title("Word documents (DOCX)")
                    .with_description(
                        "Create, read, edit and convert Word documents, with PDF and PNG \
                         export, book layouts and business templates.",
                    )
                    .with_website_url("https://github.com/zavora-ai/docx-mcp"),
            )
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(catalog::tools().to_vec())
            .with_ttl_ms(CATALOG_TTL_MS)
            .with_cache_scope(CacheScope::Public))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        catalog::tools()
            .iter()
            .find(|tool| tool.name == name)
            .cloned()
    }

    async fn call_tool(
        &self,
        mut request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if let Some(response) = self.confirm_overwrite(&mut request, &context).await? {
            return Ok(response);
        }
        let name = request.name.to_string();
        let as_task = catalog::TASK_TOOLS.contains(&name.as_str())
            && context
                .client_capabilities()
                .is_some_and(|caps| caps.supports_tasks());
        if !as_task {
            return router()
                .call(ToolCallContext::new(self, request, context))
                .await
                .map(|response| normalize(&name, response));
        }

        let server = self.clone();
        let options = TaskOptions::new()
            .with_ttl_ms(TASK_TTL_MS)
            .with_poll_interval_ms(500)
            .with_status_message(format!("running {name}"));
        let task = self.tasks.spawn(options, move |task_context| {
            Box::pin(async move {
                let call = router().call(ToolCallContext::new(&server, request, context));
                tokio::select! {
                    _ = task_context.cancelled() => Err(TaskExit::Cancelled),
                    result = call => match result.map(|response| normalize(&name, response)) {
                        Ok(CallToolResponse::Complete(result)) => Ok(result),
                        Ok(_) => Err(TaskExit::Error(ErrorData::internal_error(
                            "a task cannot return a nested task or input request",
                            None,
                        ))),
                        Err(error) => Err(TaskExit::Error(error)),
                    },
                }
            })
        });
        Ok(CallToolResponse::Task(CreateTaskResult::new(task)))
    }

    async fn get_task(
        &self,
        request: GetTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetTaskResult, ErrorData> {
        Ok(GetTaskResult::new(self.tasks.get_task(&request.task_id)?))
    }

    async fn update_task(
        &self,
        request: UpdateTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        self.tasks
            .update_task(&request.task_id, request.input_responses)
    }

    async fn cancel_task(
        &self,
        request: CancelTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        self.tasks.cancel_task(&request.task_id)
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        // Open documents are reached through the templates below, not listed
        // here: the list must not change as a side effect of other calls.
        Ok(ListResourcesResult::with_all_items(vec![Resource::new(
            "docx://templates",
            "templates",
        )
        .with_title("Business document templates")
        .with_description(
            "The business:* formats create_document accepts, with the data fields \
                     and styling keys each one takes.",
        )
        .with_mime_type("application/json")])
        .with_ttl_ms(CATALOG_TTL_MS)
        .with_cache_scope(CacheScope::Public))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        let template = |suffix: &str, name: &str, title: &str, description: &str, mime: &str| {
            ResourceTemplate::new(format!("docx://documents/{{handle}}{suffix}"), name)
                .with_title(title)
                .with_description(description)
                .with_mime_type(mime)
        };
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            template(
                "",
                "document",
                "Open document",
                "Counts, title, author and source path of an open document.",
                "application/json",
            ),
            template(
                "/text",
                "document-text",
                "Document text",
                "The open document as plain text.",
                "text/plain",
            ),
            template(
                "/markdown",
                "document-markdown",
                "Document as Markdown",
                "The open document as Markdown.",
                "text/markdown",
            ),
            template(
                "/outline",
                "document-outline",
                "Document outline",
                "The open document's headings with their levels.",
                "application/json",
            ),
        ])
        .with_ttl_ms(CATALOG_TTL_MS)
        .with_cache_scope(CacheScope::Public))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if request.uri == "docx://templates" {
            let catalog = self.list_templates().await;
            return Ok(ReadResourceResult::new(vec![ResourceContents::text(
                catalog,
                &request.uri,
            )
            .with_mime_type("application/json")])
            .with_ttl_ms(CATALOG_TTL_MS)
            .with_cache_scope(CacheScope::Public)
            .into());
        }
        self.read_document_resource(&request.uri)
            .await
            .map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_result(text: &str) -> CallToolResponse {
        CallToolResult::success(vec![ContentBlock::text(text)]).into()
    }

    #[test]
    fn an_error_object_becomes_an_error_result_without_structured_content() {
        let CallToolResponse::Complete(result) =
            normalize("read_table", text_result(r#"{"error":"TABLE_NOT_FOUND"}"#))
        else {
            panic!("complete result expected");
        };
        assert_eq!(result.is_error, Some(true));
        assert!(result.structured_content.is_none());
    }

    #[test]
    fn a_status_error_object_is_an_error_result() {
        let CallToolResponse::Complete(result) = normalize(
            "update_paragraph_text",
            text_result(r#"{"status":"error","message":"no"}"#),
        ) else {
            panic!("complete result expected");
        };
        assert_eq!(result.is_error, Some(true));
    }

    #[test]
    fn a_result_object_is_also_structured_content() {
        let CallToolResponse::Complete(result) =
            normalize("describe_document", text_result(r#"{"paragraphs":1}"#))
        else {
            panic!("complete result expected");
        };
        assert_eq!(result.is_error, Some(false));
        assert_eq!(result.structured_content, Some(json!({"paragraphs": 1})));
    }

    #[test]
    fn large_results_stay_text_only() {
        let CallToolResponse::Complete(result) =
            normalize("image_bytes", text_result(r#"{"base64":"AAAA"}"#))
        else {
            panic!("complete result expected");
        };
        assert!(result.structured_content.is_none());
        assert_eq!(result.is_error, Some(false));
    }

    #[test]
    fn unstructured_tools_declare_no_output_schema() {
        for tool in catalog::tools() {
            let unstructured = UNSTRUCTURED_TOOLS.contains(&tool.name.as_ref());
            assert_eq!(tool.output_schema.is_none(), unstructured, "{}", tool.name);
        }
    }

    #[test]
    fn effects_cover_the_file_writing_tools() {
        for name in ["save_document", "save_pdf", "render_page"] {
            assert_eq!(catalog::effect_of(name), Some(catalog::Effect::FileWrite));
        }
    }
}
