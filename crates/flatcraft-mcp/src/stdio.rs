//! The stdio transport: one client on stdin and stdout.

use rmcp::ServiceExt;
use rmcp::service::ServerInitializeError;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{FlatcraftMcp, OnChange, SharedSession};

/// Serves the tools on any reader and writer pair until the reader closes.
/// A client that closes before the handshake is a normal end.
pub async fn serve_with<R, W>(
    session: SharedSession,
    on_change: OnChange,
    reader: R,
    writer: W,
) -> anyhow::Result<()>
where
    R: AsyncRead + Send + Unpin + 'static,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let server = FlatcraftMcp::new(session, on_change);
    let running = match server.serve((reader, writer)).await {
        Ok(running) => running,
        Err(ServerInitializeError::ConnectionClosed(_)) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    running.waiting().await?;
    Ok(())
}

/// [`serve_with`] for a session with a window (`flatcraft mcp --window`):
/// when the client goes away, however it ends, the server stops, the
/// session notes that no agent is connected any more
/// (`Session::agent_disconnected`) and `on_change` wakes the window, which
/// stays open and tells the person. The window belongs to the person:
/// closing it is theirs to do.
pub async fn serve_window_with<R, W>(
    session: SharedSession,
    on_change: OnChange,
    reader: R,
    writer: W,
) -> anyhow::Result<()>
where
    R: AsyncRead + Send + Unpin + 'static,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let result = serve_with(session.clone(), on_change.clone(), reader, writer).await;
    session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .agent_disconnected = true;
    on_change();
    result
}

/// Serves on the process's stdin and stdout on a tokio runtime and returns
/// when the client closes stdin.
pub fn serve(session: SharedSession, on_change: OnChange) -> anyhow::Result<()> {
    block_on_stdio(|stdin, stdout| serve_with(session, on_change, stdin, stdout))
}

/// [`serve`] for a session with a window ([`serve_window_with`]).
pub fn serve_window(session: SharedSession, on_change: OnChange) -> anyhow::Result<()> {
    block_on_stdio(|stdin, stdout| serve_window_with(session, on_change, stdin, stdout))
}

fn block_on_stdio<F>(
    serve: impl FnOnce(tokio::io::Stdin, tokio::io::Stdout) -> F,
) -> anyhow::Result<()>
where
    F: std::future::Future<Output = anyhow::Result<()>>,
{
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (stdin, stdout) = rmcp::transport::io::stdio();
    let result = runtime.block_on(serve(stdin, stdout));
    // A pending stdin read cannot be cancelled and would hold the runtime's
    // shutdown; the client is gone, so do not wait for it.
    runtime.shutdown_background();
    result
}
