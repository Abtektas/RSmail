//! `rsmail-mcp`: the MCP server on stdin and stdout.

use rmcp::ServiceExt;
use rmcp::transport::stdio;
use rsmail_core::service::default_data_dir;
use rsmail_mcp::MailServer;
use rsmail_mcp::mail::Mailbox;
use std::path::PathBuf;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = match std::env::var_os("MAILCLIENT_DATA_DIR") {
        Some(d) => PathBuf::from(d),
        None => default_data_dir()?,
    };
    MailServer::new(Mailbox::new(&dir))
        .serve(stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
