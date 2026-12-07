//! What each tool does to its environment, as MCP tool annotations, and the
//! shape of what it returns, as output schemas.
//!
//! The table names every tool once; a test checks it against the router, so a
//! new tool cannot ship without a decision about its behaviour.

use std::sync::{Arc, OnceLock};

use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use serde_json::{json, Value};

use crate::DocxServer;

/// How a tool affects the server's documents and the file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Reads a document or the catalog; changes nothing.
    Read,
    /// Opens a new in-memory document and returns its handle.
    Create,
    /// Adds content to a document; calling it twice adds it twice.
    Append,
    /// Sets a property; calling it again with the same input changes nothing more.
    Update,
    /// Replaces or discards existing content; repeating it changes nothing more.
    Overwrite,
    /// Removes or rewrites existing content; repeating it can remove more.
    Delete,
    /// Writes a file to disk, possibly replacing one.
    FileWrite,
}

impl Effect {
    fn annotations(self, title: &str) -> ToolAnnotations {
        let (read_only, destructive, idempotent) = match self {
            Effect::Read => (true, false, true),
            Effect::Create | Effect::Append => (false, false, false),
            Effect::Update => (false, false, true),
            Effect::Overwrite | Effect::FileWrite => (false, true, true),
            Effect::Delete => (false, true, false),
        };
        // Every tool works on in-memory documents and the configured directories;
        // none reaches the network, so the world is closed.
        ToolAnnotations::with_title(title)
            .read_only(read_only)
            .destructive(destructive)
            .idempotent(idempotent)
            .open_world(false)
    }
}

/// Every tool and its effect, in name order.
pub(crate) const TOOL_EFFECTS: &[(&str, Effect)] = &[
    ("add_bookmark", Effect::Append),
    ("add_building_block", Effect::Append),
    ("add_chart", Effect::Append),
    ("add_comment", Effect::Append),
    ("add_comment_range", Effect::Append),
    ("add_content_control", Effect::Append),
    ("add_custom_list", Effect::Append),
    ("add_custom_xml", Effect::Append),
    ("add_equation", Effect::Append),
    ("add_field", Effect::Append),
    ("add_footnote", Effect::Append),
    ("add_footnote_ref", Effect::Append),
    ("add_form_checkbox", Effect::Append),
    ("add_form_dropdown", Effect::Append),
    ("add_form_text_field", Effect::Append),
    ("add_hyperlink", Effect::Append),
    ("add_image", Effect::Append),
    ("add_list", Effect::Append),
    ("add_page_background", Effect::Append),
    ("add_section_break", Effect::Append),
    ("add_shape", Effect::Append),
    ("add_table", Effect::Append),
    ("add_table_row", Effect::Append),
    ("add_text_box", Effect::Append),
    ("add_text_effect", Effect::Append),
    ("add_theme_colored_text", Effect::Append),
    ("add_toc", Effect::Append),
    ("add_tracked_delete", Effect::Append),
    ("add_tracked_insert", Effect::Append),
    ("audit_accessibility", Effect::Read),
    ("close_document", Effect::Overwrite),
    ("create_document", Effect::Create),
    ("create_novel", Effect::Create),
    ("cross_reference", Effect::Append),
    ("delete_content", Effect::Delete),
    ("describe_document", Effect::Read),
    ("document_outline", Effect::Read),
    ("editable_html", Effect::Read),
    ("embed_font", Effect::Append),
    ("format_table", Effect::Update),
    ("format_table_cell", Effect::Update),
    ("get_metadata", Effect::Read),
    ("image_bytes", Effect::Read),
    ("insert_callout", Effect::Append),
    ("insert_chapter_opening", Effect::Append),
    ("insert_code_block", Effect::Append),
    ("insert_paragraph", Effect::Append),
    ("insert_run", Effect::Append),
    ("insert_scene_break", Effect::Append),
    ("insert_table_with_data", Effect::Append),
    ("layout_frames", Effect::Read),
    ("list_templates", Effect::Read),
    ("list_tracked_changes", Effect::Read),
    ("merge_documents", Effect::Append),
    ("merge_table_cells", Effect::Update),
    ("open_document", Effect::Create),
    ("page_layout", Effect::Read),
    ("protect_document", Effect::Update),
    ("read_paragraph", Effect::Read),
    ("read_paragraphs", Effect::Read),
    ("read_table", Effect::Read),
    ("render_page", Effect::FileWrite),
    ("replace_regex", Effect::Delete),
    ("replace_text", Effect::Delete),
    ("reply_to_comment", Effect::Append),
    ("resolve_comment", Effect::Update),
    ("resolve_tracked_changes", Effect::Overwrite),
    ("save_document", Effect::FileWrite),
    ("save_pdf", Effect::FileWrite),
    ("search_text", Effect::Read),
    ("set_document_settings", Effect::Update),
    ("set_drop_cap", Effect::Update),
    ("set_header_footer", Effect::Overwrite),
    ("set_line_numbering", Effect::Update),
    ("set_metadata", Effect::Update),
    ("set_page_layout", Effect::Update),
    ("set_paragraph_format", Effect::Update),
    ("set_paragraph_runs", Effect::Overwrite),
    ("set_paragraph_style", Effect::Update),
    ("set_table_cell", Effect::Overwrite),
    ("set_theme", Effect::Update),
    ("set_watermark", Effect::Update),
    ("style_table_banded", Effect::Update),
    ("to_html", Effect::Read),
    ("to_markdown", Effect::Read),
    ("to_plain_text", Effect::Read),
    ("unprotect_document", Effect::Update),
    ("update_paragraph_text", Effect::Overwrite),
];

/// Tools that run as MCP tasks when the client supports the tasks extension:
/// the ones that lay out and render the whole document.
pub(crate) const TASK_TOOLS: &[&str] = &["render_page", "save_pdf"];

/// Tools whose results can run to megabytes; they return text only, without a
/// duplicate structured copy, and so declare no output schema.
pub(crate) const UNSTRUCTURED_TOOLS: &[&str] = &["image_bytes", "layout_frames"];

pub(crate) fn effect_of(name: &str) -> Option<Effect> {
    TOOL_EFFECTS
        .binary_search_by(|(tool, _)| tool.cmp(&name))
        .ok()
        .map(|i| TOOL_EFFECTS[i].1)
}

/// `add_toc` → "Add TOC"; `save_pdf` → "Save PDF".
fn title_of(name: &str) -> String {
    name.split('_')
        .map(|word| match word {
            "toc" | "pdf" | "html" | "xml" | "docx" => word.to_ascii_uppercase(),
            _ => {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn schema(value: Value) -> Arc<JsonObject> {
    match value {
        Value::Object(map) => Arc::new(map),
        _ => unreachable!("output schemas are written as objects"),
    }
}

/// The schema of a successful result, for tools whose result has a stable
/// shape worth describing; every other tool returns an object.
fn output_schema_of(name: &str) -> Value {
    let handle = json!({
        "type": "object",
        "properties": {
            "handle": {"type": "string", "description": "Pass as document_handle to the other tools."},
            "path": {"type": "string", "description": "The resolved file the document was opened from."}
        },
        "required": ["handle"]
    });
    let saved = json!({
        "type": "object",
        "properties": {
            "saved": {"type": "string", "description": "The output_path as given."},
            "rendered": {"type": "string", "description": "The output_path as given."},
            "path": {"type": "string", "description": "The resolved file that was written."},
            "bytes": {"type": "integer", "minimum": 0},
            "replaced_existing": {"type": "boolean", "description": "Whether an existing file was replaced."}
        },
        "required": ["path", "bytes"]
    });
    let paragraph = json!({
        "type": "object",
        "properties": {
            "index": {"type": "integer", "minimum": 0},
            "text": {"type": "string"},
            "outline_level": {"type": ["string", "null"], "description": "The paragraph's style id."}
        },
        "required": ["index", "text"]
    });
    match name {
        "create_document" | "create_novel" | "open_document" => handle,
        "save_document" | "save_pdf" => saved,
        "render_page" => json!({
            "type": "object",
            "properties": {
                "rendered": {"type": "string", "description": "The output_path as given."},
                "path": {"type": "string", "description": "The resolved file that was written; absent when the image is returned instead."},
                "bytes": {"type": "integer", "minimum": 0},
                "replaced_existing": {"type": "boolean"},
                "page_index": {"type": "integer", "minimum": 0},
                "mime_type": {"type": "string", "description": "Set when the image is returned in the result."}
            },
            "required": ["bytes"]
        }),
        "describe_document" => json!({
            "type": "object",
            "properties": {
                "paragraphs": {"type": "integer", "minimum": 0},
                "tables": {"type": "integer", "minimum": 0},
                "content_elements": {"type": "integer", "minimum": 0, "description": "Paragraphs plus tables; the body position that appends."},
                "word_count": {"type": "integer", "minimum": 0}
            },
            "required": ["paragraphs", "tables", "content_elements", "word_count"]
        }),
        "read_paragraph" => paragraph,
        "read_paragraphs" => json!({
            "type": "object",
            "properties": {
                "total": {"type": "integer", "minimum": 0},
                "offset": {"type": "integer", "minimum": 0},
                "count": {"type": "integer", "minimum": 0},
                "paragraphs": {"type": "array", "items": paragraph}
            },
            "required": ["total", "offset", "count", "paragraphs"]
        }),
        "read_table" => json!({
            "type": "object",
            "properties": {
                "table_index": {"type": "integer", "minimum": 0},
                "rows": {"type": "integer", "minimum": 0},
                "columns": {"type": "integer", "minimum": 0},
                "data": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}}
            },
            "required": ["table_index", "rows", "columns", "data"]
        }),
        "search_text" => json!({
            "type": "object",
            "properties": {
                "query": {"type": "string"},
                "matches": {"type": "integer", "minimum": 0},
                "results": {"type": "array", "items": {
                    "type": "object",
                    "properties": {"index": {"type": "integer"}, "text": {"type": "string"}},
                    "required": ["index", "text"]
                }}
            },
            "required": ["query", "matches", "results"]
        }),
        "get_metadata" => json!({
            "type": "object",
            "properties": {
                "title": {"type": ["string", "null"]},
                "author": {"type": ["string", "null"]},
                "subject": {"type": ["string", "null"]},
                "keywords": {"type": ["string", "null"]},
                "word_count": {"type": "integer", "minimum": 0}
            },
            "required": ["word_count"]
        }),
        "document_outline" => json!({
            "type": "object",
            "properties": {
                "outline": {"type": "array", "items": {
                    "type": "object",
                    "properties": {"level": {"type": "integer"}, "text": {"type": "string"}},
                    "required": ["level", "text"]
                }}
            },
            "required": ["outline"]
        }),
        "list_tracked_changes" => json!({
            "type": "object",
            "properties": {
                "count": {"type": "integer", "minimum": 0},
                "changes": {"type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "string"},
                        "author": {"type": "string"},
                        "kind": {"enum": ["insertion", "deletion"]}
                    },
                    "required": ["id", "author", "kind"]
                }}
            },
            "required": ["count", "changes"]
        }),
        "to_plain_text" => json!({
            "type": "object",
            "properties": {"text": {"type": "string"}},
            "required": ["text"]
        }),
        "to_markdown" => json!({
            "type": "object",
            "properties": {"markdown": {"type": "string"}},
            "required": ["markdown"]
        }),
        "to_html" | "editable_html" => json!({
            "type": "object",
            "properties": {"html": {"type": "string"}},
            "required": ["html"]
        }),
        _ => json!({
            "type": "object",
            "description": "The tool's result fields, as its description names them."
        }),
    }
}

/// The full tool catalog: the router's definitions with titles, annotations
/// and output schemas filled in, in name order.
pub(crate) fn tools() -> &'static [Tool] {
    static TOOLS: OnceLock<Vec<Tool>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        DocxServer::tool_router()
            .list_all()
            .into_iter()
            .map(|mut tool| {
                let title = title_of(&tool.name);
                let effect = effect_of(&tool.name).unwrap_or(Effect::Delete);
                tool.annotations = Some(effect.annotations(&title));
                tool.output_schema = (!UNSTRUCTURED_TOOLS.contains(&tool.name.as_ref()))
                    .then(|| schema(output_schema_of(&tool.name)));
                tool.title = Some(title);
                tool
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_names_every_routed_tool_exactly_once() {
        let routed: Vec<String> = DocxServer::tool_router()
            .list_all()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        let tabled: Vec<String> = TOOL_EFFECTS.iter().map(|(n, _)| n.to_string()).collect();
        assert_eq!(
            routed, tabled,
            "keep TOOL_EFFECTS in name order and in step with the router"
        );
    }

    #[test]
    fn task_tools_exist() {
        for name in TASK_TOOLS {
            assert!(effect_of(name).is_some(), "{name}");
        }
    }

    #[test]
    fn writes_to_disk_and_deletions_are_destructive() {
        for name in [
            "save_document",
            "save_pdf",
            "render_page",
            "delete_content",
            "close_document",
        ] {
            let annotations = effect_of(name).unwrap().annotations(name);
            assert_eq!(annotations.read_only_hint, Some(false), "{name}");
            assert_eq!(annotations.destructive_hint, Some(true), "{name}");
        }
        let read = effect_of("read_paragraphs").unwrap().annotations("x");
        assert_eq!(read.read_only_hint, Some(true));
    }

    #[test]
    fn titles_read_as_words() {
        assert_eq!(title_of("add_toc"), "Add TOC");
        assert_eq!(title_of("save_pdf"), "Save PDF");
        assert_eq!(title_of("read_paragraphs"), "Read Paragraphs");
    }
}
