# Changelog

## [3.0.0] - Unreleased

### Breaking

- File access is confined to the directories in `DOCX_MCP_ROOTS` (default: the
  working directory). Paths are canonicalized, so `..` and symbolic links
  cannot leave them; relative paths resolve against the first directory. A
  server started in the file-system root (as some desktop hosts start servers)
  with no `DOCX_MCP_ROOTS` refuses every file tool instead of treating the
  whole disk as its directory.
- `save_document`, `save_pdf` and `render_page` replace an existing file only
  when the document was opened from it or last wrote it; any other existing
  file needs the new `overwrite: true` argument. Results report
  `replaced_existing`. The rule is the same as the Excel and slides servers',
  and it does not depend on the host: the server no longer asks through
  elicitation, which also ignored `overwrite: true` on hosts that declined
  automatically. Outputs must end in `.docx`/`.docm`/`.dotx`/`.dotm`, `.pdf`
  or `.png`.
- `create_document` refuses an unknown `format` (such as `business:typo` or
  `Business:Invoice`) instead of returning a blank document.
- `add_comment_range` marks text the paragraph already contains, named by the
  new `commented_text` argument, and refuses text the paragraph does not
  contain; it no longer inserts the text a second time. `add_comment` refuses
  an id in use, and `reply_to_comment` an id in use or an unknown parent.
- Built on `zavora-docx` 0.2, whose types appear in the public `engine` API.
- `DocxServer::render_page` returns a `CallToolResult` (text, or text and
  image), and `RenderPageInput::output_path` is an `Option`.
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
- `render_page` without `output_path` returns the PNG as image content, so an
  agent can look at the page.
- `create_document` sets the document title from `title`.
- `cross_reference` returns the text the reference shows (`shows`), and a
  warning when no paragraph holds the bookmark.

### Changed

- Upgraded `rmcp` from 3.1.2 to 3.12.1 (MCP 2026-07-28, with the 2025-11-25
  `initialize` handshake kept), with default features off so the
  unmaintained `chrono` is no longer linked.
- Writes go through a temporary file and a rename.
- Insert tools report the position they actually used when the requested
  index is past the end.
- Catalog lists (tools, resources, templates) carry a one-hour public cache
  hint; document reads carry none.
- `add_image` keeps the picture's aspect ratio: with one of `width` and
  `height` it computes the other, and with neither it uses the image's own
  size at 96 dpi, scaled down to the text width (previously 4 x 3 inches). It
  reads the format from the file's bytes, refuses a file that is not a PNG,
  JPEG, GIF, BMP or TIFF image, refuses sizes outside 0-22 inches, writes
  `alt_text` as the picture's alternative text, and reports the size used.
- `set_header_footer` turns `{{PAGE}}` and `{{NUMPAGES}}` into page fields.
- `add_toc` writes each entry with its page number from the layout and no
  longer makes Word ask to update fields on open.
- `document_outline` and the `/outline` resource return the whole heading
  tree; lower levels were dropped.
- Documents the server creates open in Word without "Compatibility Mode".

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
- A document Word wrote, opened and saved by the server (even unchanged),
  opened in Word only after a repair prompt: the engine dropped namespace
  declarations from the parts it rewrote. Saving an opened document also
  broke its complex fields and comment anchors and lost its existing
  comments when a comment was added.
- `merge_documents` wrote references to pictures, charts, links, comments and
  footnotes that did not exist in the result, which Word reported as
  unreadable; it now copies them in under new ids and renames clashing
  bookmarks.
- Text with `&`, `<`, `>` or quotes broke the file in `add_bookmark`,
  `cross_reference`, `add_field`, the three form-field tools,
  `add_tracked_insert`, `add_tracked_delete`, `set_watermark` and `set_theme`
  (and in a kitchen-sink document using them); Word refused to open it.
- A table of contents was blank and `{{PAGE}}` was literal text in the
  server's own PDF and PNG output; TOC page numbers now line up at the right
  margin.
- PDF and PNG output dropped or repeated letters after a ligature
  ("Subsection" as "Subsection d"), drew every word of a footnote on top of
  the others, left out footnotes added since the last save, and wrapped a
  landscape section's text at the portrait width.
- macOS Quick Look stopped responding on any document with a chart: charts
  now embed their data workbook, which Word's "Edit Data" also needs.
- An image or chart added to an opened file no longer overwrites one of the
  file's own media or chart parts.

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
