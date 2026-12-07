//! docx-mcp-server — DOCX MCP Server with professional book formatting.
//!
//! 88 tools for creating, reading, editing, formatting, and converting Word documents,
//! read-only document resources, and MCP tasks for whole-document rendering.
//! Powered by zavora-docx for paragraph shading, borders, syntax highlighting, and PDF export.
//!
//! File access is confined by [`policy::FsPolicy`]; see its documentation for the
//! environment variables that configure it.

mod catalog;
pub mod engine;
mod handler;
pub mod policy;
pub mod server;

pub use policy::FsPolicy;
pub use server::DocxServer;
