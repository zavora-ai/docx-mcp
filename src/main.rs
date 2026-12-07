#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use rmcp::{transport::stdio, ServiceExt};

    // stdout carries the protocol; logs go to stderr (RUST_LOG, default warn).
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let server = docx_mcp_server::DocxServer::new();
    tracing::info!(
        roots = ?server.policy().roots(),
        max_file_bytes = server.policy().max_file_bytes,
        max_documents = server.policy().max_documents,
        "serving over stdio"
    );
    server.serve(stdio()).await?.waiting().await?;
    Ok(())
}
