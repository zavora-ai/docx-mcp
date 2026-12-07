# docx-mcp-server

[![Crates.io](https://img.shields.io/crates/v/docx-mcp-server.svg)](https://crates.io/crates/docx-mcp-server)
[![Docs.rs](https://docs.rs/docx-mcp-server/badge.svg)](https://docs.rs/docx-mcp-server)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![ADK-Rust Enterprise](https://img.shields.io/badge/ADK--Rust-Enterprise-purple.svg)](https://enterprise.adk-rust.com)

88 MCP tools for creating, reading, editing, formatting, and converting Microsoft Word (.docx) documents — plus KDP book layouts and a library of 21 parameterized business templates. Pure Rust, local-first, no Microsoft Office required.

## Install

```bash
cargo install docx-mcp-server
```

## Configure

The server speaks MCP over stdio. It reads and writes files only inside its
allowed directories, which default to the directory it is started in. Some
desktop hosts start servers from the file-system root; started there without
`DOCX_MCP_ROOTS`, the server refuses every file path until the variable names
a directory.

| Variable | Default | Meaning |
|----------|---------|---------|
| `DOCX_MCP_ROOTS` | the working directory, unless it is the file-system root | Directories the server may read and write, separated like `PATH` (`:` on Unix, `;` on Windows). A relative tool path resolves against the first. |
| `DOCX_MCP_MAX_FILE_BYTES` | `268435456` (256 MiB) | Largest file a tool may read: a .docx, an image, a font, a logo. |
| `DOCX_MCP_MAX_DOCUMENTS` | `64` | Most documents open at once. |
| `RUST_LOG` | `warn` | Log filter; logs go to stderr, never stdout. |

### Hosts that read an `mcpServers` file

```json
{
  "mcpServers": {
    "docx": {
      "command": "docx-mcp-server",
      "env": { "DOCX_MCP_ROOTS": "/Users/me/Documents/word" }
    }
  }
}
```

### VS Code (`.vscode/mcp.json`)

```json
{
  "servers": {
    "docx": {
      "type": "stdio",
      "command": "docx-mcp-server",
      "env": { "DOCX_MCP_ROOTS": "${workspaceFolder}" }
    }
  }
}
```

### Embedding

```rust
use docx_mcp_server::{DocxServer, FsPolicy};
use rmcp::{ServiceExt, transport::stdio};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let policy = FsPolicy::new(vec!["/srv/documents".into()]);
    DocxServer::with_policy(policy).serve(stdio()).await?.waiting().await?;
    Ok(())
}
```

`DocxServer::new()` reads the environment variables above.

## Highlights

- **88 tools** spanning document lifecycle, reading, writing, formatting, tables, media, math/charts/shapes, accessibility review, and export to PDF / PNG / HTML / Markdown / plain text.
- **KDP book formats** — `create_document` accepts `kdp:technical`, `kdp:novel`, `kdp:cookbook`, `kdp:children`, `kdp:interior_design`, `kdp:encyclopedia`, `kdp:manga`.
- **21 business templates** — publication-grade, fully parameterized via a `data` object (see below).
- **Discovery** — `list_templates` returns every template's structured `data_fields` (name + type + item shape) and the universal `style_params`, so an agent can learn the schema programmatically.

## Business templates

`create_document` accepts a `business:*` format plus an optional `data` object that fills the template (missing keys keep a placeholder, so it also works as a blank scaffold). Priced documents auto-sum their line-item totals.

```
report · resume · letter · memo · invoice · newsletter · academic ·
proposal · agenda · press_release · certificate · cover_letter ·
fax_cover · quote · purchase_order · receipt · flyer · contract ·
meeting_minutes · sign_in_sheet · business_plan
```

Every template also accepts universal styling keys: `accent` (hex brand color), `logo` (image path inside the allowed directories), `logo_align`, `logo_height`, `heading_font`, `body_font`.

```jsonc
// create_document
{
  "format": "business:invoice",
  "data": {
    "accent": "#1F6F54",
    "logo": "brand/logo.png",
    "company": "Northwind Studio",
    "number": "INV-2048",
    "bill_to": "Acme Corp",
    "items": [
      { "description": "Brand identity design", "qty": 1, "price": 4500 },
      { "description": "Website UI (12 screens)", "qty": 12, "price": 350 }
    ]
  }
}
// → TOTAL auto-summed to $8,700.00
```

Call `list_templates` to discover the accepted `data_fields` and `style_params` for every format.

## Tools

Every tool carries MCP annotations (`readOnlyHint`, `destructiveHint`,
`idempotentHint`, `openWorldHint: false`) and a title. Successful results are
returned as JSON text and as `structuredContent`; failures are `isError`
results whose text says what to change. The read tools below and the
lifecycle tools also declare a precise `outputSchema`; `image_bytes` and
`layout_frames`, whose results can run to megabytes, return text only.

| Effect | Annotations | Tools |
|--------|-------------|-------|
| Read | read-only | `audit_accessibility`, `describe_document`, `document_outline`, `editable_html`, `get_metadata`, `image_bytes`, `layout_frames`, `list_templates`, `list_tracked_changes`, `page_layout`, `read_paragraph`, `read_paragraphs`, `read_table`, `search_text`, `to_html`, `to_markdown`, `to_plain_text` |
| Create a handle | additive | `create_document`, `create_novel`, `open_document` |
| Add content | additive, not idempotent | `add_bookmark`, `add_building_block`, `add_chart`, `add_comment`, `add_comment_range`, `add_content_control`, `add_custom_list`, `add_custom_xml`, `add_equation`, `add_field`, `add_footnote`, `add_footnote_ref`, `add_form_checkbox`, `add_form_dropdown`, `add_form_text_field`, `add_hyperlink`, `add_image`, `add_list`, `add_page_background`, `add_section_break`, `add_shape`, `add_table`, `add_table_row`, `add_text_box`, `add_text_effect`, `add_theme_colored_text`, `add_toc`, `add_tracked_delete`, `add_tracked_insert`, `cross_reference`, `embed_font`, `insert_callout`, `insert_chapter_opening`, `insert_code_block`, `insert_paragraph`, `insert_run`, `insert_scene_break`, `insert_table_with_data`, `merge_documents`, `reply_to_comment` |
| Set a property | idempotent | `format_table`, `format_table_cell`, `merge_table_cells`, `protect_document`, `resolve_comment`, `set_document_settings`, `set_drop_cap`, `set_line_numbering`, `set_metadata`, `set_page_layout`, `set_paragraph_format`, `set_paragraph_style`, `set_theme`, `set_watermark`, `style_table_banded`, `unprotect_document` |
| Replace content | destructive, idempotent | `close_document`, `resolve_tracked_changes`, `set_header_footer`, `set_paragraph_runs`, `set_table_cell`, `update_paragraph_text` |
| Remove or rewrite | destructive | `delete_content`, `replace_regex`, `replace_text` |
| Write to disk | destructive, idempotent | `render_page`, `save_document`, `save_pdf` |

**Positions.** `index` on the insert tools, `add_table`, `add_toc`,
`add_section_break`, `add_page_background`, `delete_content`,
`update_paragraph_text` and `set_paragraph_runs` counts paragraphs and tables
together; `describe_document`'s `content_elements` is the end, and an index
past it appends. `read_paragraph`, `set_paragraph_style`,
`set_paragraph_format` and every `paragraph_index` count paragraphs only.

**Pages as images.** `render_page` writes the PNG to `output_path`, or, when
`output_path` is left out, returns it as an image content block beside a short
JSON summary, so the agent can look at the page.

## Resources

| URI | Content |
|-----|---------|
| `docx://templates` | The business template catalog, as `list_templates` returns it |
| `docx://documents/{handle}` | Counts, title, author and source path of an open document |
| `docx://documents/{handle}/text` | The document as plain text |
| `docx://documents/{handle}/markdown` | The document as Markdown |
| `docx://documents/{handle}/outline` | The document's headings |

Open documents are reached through the templates rather than listed, so
`resources/list` does not change as a side effect of other calls.

## Security

- **Path confinement.** Every path is canonicalized, with symbolic links and
  `..` resolved, and must land inside `DOCX_MCP_ROOTS`. A file outside cannot
  be read into a document (and so cannot be read back out through
  `image_bytes`), and nothing is written outside.
- **Overwrite protection.** `save_document`, `save_pdf` and `render_page` may
  replace the file a document handle opened or last wrote. Any other existing
  file is replaced only with `overwrite: true`; without it the call fails and
  names the file. Results report `replaced_existing`. The rule is the same on
  every client: the server sends no elicitation request. Outputs must carry
  their extension (`.docx`, `.pdf`, `.png`) and are written through a
  temporary file and a rename, so a failed write leaves no partial file.
- **Hostile documents.** Opening reads at most `DOCX_MCP_MAX_FILE_BYTES` and
  inflates within the engine's ZIP limits, so a ZIP bomb is refused. The
  engine never expands DTD entities and never fetches external relationships
  (remote templates, linked images). Generated HTML drops `javascript:`-style
  links and escapes every style value.
- **Bounded state.** Handles are random UUIDs; at most
  `DOCX_MCP_MAX_DOCUMENTS` are open; tables are capped at 50 000 cells and
  renders at 600 dpi and 100 megapixels.

## Limitations

What the server and its engine do not do, so an agent can plan around it:

| Area | Limitation |
|------|------------|
| PDF and PNG output | Charts, equations, shapes, text boxes and content controls are saved in the .docx but not drawn. Comments are not drawn. Endnotes are drawn at the foot of the page that refers to them, and an endnote numbered like a footnote on the same page shows the footnote's text |
| Fields | `PAGE`, `NUMPAGES`, the table of contents and its page references are filled in from the server's layout. Other fields (`DATE`, `REF`, form-field results) keep the text they were written with until Word updates them; read tools show that text only after a save and reopen |
| Read-backs before a save | Equations, charts, shapes, text boxes and content controls are counted as paragraphs, and charts and shapes reach the accessibility audit, only after the document is saved and reopened, so paragraph indices can move by that number on reopen |
| Table of contents | Entries are written once, from the layout when `add_toc` runs, and their page numbers are refreshed on save; headings added later appear only after another `add_toc` or Word's "Update Table" |
| Notes and comments | A footnote without `add_footnote_ref`, and a comment from `add_comment` without a range, are saved but Word shows neither |
| `merge_documents` | Headers, footers and the other document's last section settings are not copied; a comment from the other document's file keeps its text but not its formatting |
| Images | Size is read from PNG, JPEG, GIF and BMP headers; a TIFF is placed at 4 x 3 in unless both `width` and `height` are given |
| Opened files | A document opened from disk keeps its own Word compatibility setting, so an old file still opens in Compatibility Mode |
| Errors | Error results are text with guidance, without a machine-readable category |
| Drop caps | `to_plain_text` puts a drop-capped first letter on its own line |
| Tracked changes | `add_tracked_insert` and `add_tracked_delete` date every change 2026-01-01, and changes in two paragraphs can share an id; Word opens such files without complaint |

## Architecture

- **In-memory document store** — documents stay open until `close_document`
  or until the server exits, up to `DOCX_MCP_MAX_DOCUMENTS`
- **UUID handles** — documents referenced by handle, not file path
- **Pure Rust** — built on [`zavora-docx` 0.2](https://crates.io/crates/zavora-docx) for OOXML, layout, and PDF/PNG/HTML/Markdown rendering
- **No system deps** — no LibreOffice, no Microsoft Office

## Example workflow

```
Agent: list_templates()
  → discovers business:invoice accepts items[{description,qty,price,amount?}]

Agent: create_document(format: "business:invoice", data: { company: "...", items: [...] })
  → handle: "abc-123..."

Agent: render_page(document_handle: "abc-123", page_index: 0)
  → the page as a PNG image content block, for the agent to look at
Agent: save_document(document_handle: "abc-123", output_path: "invoices/inv-2048.docx")
  → saved, replaced_existing: false
```

## License

Apache-2.0

---

Document engine: [`zavora-docx`](https://crates.io/crates/zavora-docx), itself built on [rdocx](https://github.com/tensorbee/rdocx) by Atul Sharma.

Part of the [ADK-Rust Enterprise](https://enterprise.adk-rust.com) MCP server ecosystem. Built with ❤️ by [Zavora AI](https://zavora.ai)

## MCP protocol and capabilities

Built with [`rmcp` 3.12.1](https://github.com/modelcontextprotocol/rust-sdk/releases/tag/rmcp-v3.12.1)
on Rust 1.94.1 or newer. The server implements MCP **2026-07-28**, the current
revision (stateless requests with per-request `_meta`, `server/discover`,
`resultType`, cache hints, multi-round-trip input requests), and keeps the
`initialize` handshake for clients on 2025-11-25 and earlier.

| Capability | Status |
|------------|--------|
| Tools with annotations, titles, output schemas, `structuredContent`, `isError` | Yes |
| Resources and resource templates | Yes (see above) |
| Tasks extension (`io.modelcontextprotocol/tasks`) | `render_page` and `save_pdf` run as tasks for clients that declare it |
| Elicitation | Not used: replacing a file the handle did not open or write needs `overwrite: true` |
| Cache hints (`ttlMs`, `cacheScope`) | Catalogs: one hour, public; document reads: zero, private |
| Server identity and instructions | `serverInfo` with name, version, title, description and website; usage instructions |
| Prompts, completions, subscriptions | Not offered |
| Logging capability | Not offered (deprecated in 2026-07-28); logs go to stderr |
| Transports | stdio |
