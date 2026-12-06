# Changelog

## [3.0.0] - Unreleased

### Breaking

- File access is confined to the directories in `DOCX_MCP_ROOTS` (default: the
  working directory). Paths are canonicalized, so `..` and symbolic links
  cannot leave them; relative paths resolve against the first directory.
- `save_document`, `save_pdf` and `render_page` refuse to replace an existing
  file the server neither opened nor wrote, unless the user confirms through
  elicitation (MCP 2026-07-28 hosts) or the call passes the new `overwrite`
  argument. Outputs must end in `.docx`/`.docm`/`.dotx`/`.dotm`, `.pdf` or
  `.png`.
- Built on `zavora-docx` 0.2, whose types appear in the public `engine` API.
- `render_page` and `save_pdf` run as MCP tasks for hosts that declare the
  tasks extension; `insert_run` no longer does.
- The `adk-mcp-sdk` git dependency is gone; `DocxServer` implements
  `rmcp::ServerHandler` itself.

### Added

- MCP tool annotations on every tool (`readOnlyHint`, `destructiveHint`,
  `idempotentHint`, `openWorldHint`) and human-readable titles. The previous
  release annotated none, so hosts assumed every tool could destroy data.
- `structuredContent` on every successful result except `image_bytes` and
  `layout_frames`, with precise output schemas for the read and lifecycle
  tools; failures are `isError` results instead of successful ones.
- Resources: `docx://templates` and the templates
  `docx://documents/{handle}`, `/text`, `/markdown` and `/outline`.
- Server identity (name, version, title, description, website) and
  instructions; previously the server reported itself as `rmcp`.
- `DOCX_MCP_MAX_FILE_BYTES` (default 256 MiB) bounds every file read;
  `DOCX_MCP_MAX_DOCUMENTS` (default 64) bounds open documents.
- `DocxServer::with_policy` and `FsPolicy` for embedding.
- Logs go to stderr, filtered by `RUST_LOG`.

### Changed

- Upgraded `rmcp` from 3.1.2 to 3.12.1 (MCP 2026-07-28, with the 2025-11-25
  `initialize` handshake kept), with default features off so the
  unmaintained `chrono` is no longer linked.
- Writes go through a temporary file and a rename.
- Insert tools report the position they actually used when the requested
  index is past the end.
- Catalog lists (tools, resources, templates) carry a one-hour public cache
  hint; document reads carry none.

### Fixed

- `set_paragraph_runs` read the style by paragraph count but removed by body
  position, so in a document with a table above the edit it deleted the table
  or rewrote the wrong paragraph. Both now use the body position, and a
  position that is not a paragraph is refused.
- `add_image`, `add_page_background`, `embed_font`, `merge_documents`,
  `open_document` and template logos could read any file on the machine;
  `image_bytes` then returned it, so a prompt-injected agent could exfiltrate
  files such as SSH keys.
- An unknown handle now says how to get a valid one.
- `merge_table_cells` caps a horizontal span at 1000 columns.

## [2.2.1] - 2026-08-25

### Security

- Upgraded the bundled `zavora-docx` engine to 0.1.4, closing the known
  `quick-xml` denial-of-service advisories while preserving escaped metadata and
  entity references.

## [2.2.0] - 2026-08-14

### Added
- MCP 2026-07-28 stateless request metadata, configured Tasks, discovery/cache
  hints, and legacy MCP 2025-11-25 compatibility.
- Restored the advertised Rust syntax highlighting path for inserted code blocks
  and added protocol-level regression coverage for both supported revisions.

### Changed
- Published against the complete `zavora-docx` 0.1.3 engine stack without
  removing any of the server's 88 tools or 21 business templates.
- Raised the MSRV to Rust 1.94.1 and upgraded to rmcp 3.1.2.
