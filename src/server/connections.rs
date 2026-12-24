//! How long visitors' connections stay open, with or without HTTPS.
//!
//! Browsers keep a connection open after a page, in case they need another.
//! Each open one costs memory, and someone could open thousands and send
//! nothing. So connections that stay silent are closed after a while;
//! browsers open a new one by themselves when they need it.

use std::future::Future;
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum_server::accept::Accept;
use axum_server::{Handle, Server};
use hyper_util::rt::TokioTimer;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::Sleep;

/// How long a visitor may take to send a request's address and headers, and
/// how long a connection may wait for its next request. It doesn't limit how
/// long an upload, a download or making a page takes.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long setting up a connection (the HTTPS handshake) may take.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// When Bloogla stops, how long visitors get to finish what they're loading.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

/// A server on `listener` that stops after `shutdown`. `acceptor` sets up
/// each connection: HTTPS (see `tls`), or nothing for plain HTTP.
pub fn build_server<A>(
    listener: TcpListener,
    acceptor: A,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<Server<SocketAddr, TimeoutAcceptor<A>>> {
    build_server_with_timeout(listener, acceptor, shutdown, IDLE_TIMEOUT)
}

fn build_server_with_timeout<A>(
    listener: TcpListener,
    acceptor: A,
    shutdown: impl Future<Output = ()> + Send + 'static,
    idle: Duration,
) -> io::Result<Server<SocketAddr, TimeoutAcceptor<A>>> {
    let handle = Handle::new();
    let stopping = handle.clone();
    tokio::spawn(async move {
        shutdown.await;
        stopping.graceful_shutdown(Some(SHUTDOWN_TIMEOUT));
    });

    let mut server = axum_server::from_tcp(listener)?
        .handle(handle)
        .acceptor(TimeoutAcceptor { acceptor, idle });
    let builder = server.http_builder();
    // Without a timer, hyper ignores its time limits.
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(idle);
    // HTTP/2 connections are asked now and then whether anyone is still there.
    builder
        .http2()
        .timer(TokioTimer::new())
        .keep_alive_interval(idle);
    Ok(server)
}

/// Sets up connections with `acceptor`, and gives up on ones that take too
/// long or never send anything.
#[derive(Clone)]
pub struct TimeoutAcceptor<A> {
    acceptor: A,
    idle: Duration,
}

impl<A, S> Accept<TcpStream, S> for TimeoutAcceptor<A>
where
    A: Accept<TcpStream, S>,
    A::Future: Send + 'static,
{
    type Stream = FirstByteTimeout<A::Stream>;
    type Service = A::Service;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, Self::Service)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let accepting = self.acceptor.accept(stream, service);
        let idle = self.idle;
        Box::pin(async move {
            let (stream, service) = tokio::time::timeout(HANDSHAKE_TIMEOUT, accepting).await??;
            let waiting = Some(Box::pin(tokio::time::sleep(idle)));
            Ok((FirstByteTimeout { stream, waiting }, service))
        })
    }
}

/// A connection that's closed when nothing arrives on it at first. (hyper's
/// own time limit only starts with the first byte.)
pub struct FirstByteTimeout<S> {
    stream: S,
    /// Runs out when the visitor stays silent; `None` once they've spoken.
    waiting: Option<Pin<Box<Sleep>>>,
}

impl<S: AsyncRead + Unpin> AsyncRead for FirstByteTimeout<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let answer = Pin::new(&mut self.stream).poll_read(cx, buffer);
        if answer.is_ready() {
            self.waiting = None;
        } else if let Some(waiting) = &mut self.waiting
            && waiting.as_mut().poll(cx).is_ready()
        {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        answer
    }
}

/// Sending isn't limited: it's passed on as it is.
impl<S: AsyncWrite + Unpin> AsyncWrite for FirstByteTimeout<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        parts: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, parts)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::routing::get;
    use axum_server::accept::DefaultAcceptor;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A small site that closes silent connections after 0.3 seconds, with
    /// one page that takes longer than that to make.
    fn start() -> SocketAddr {
        let listener = crate::server::listen(([127, 0, 0, 1], 0).into()).unwrap();
        let address = listener.local_addr().unwrap();
        let slow = || async {
            tokio::time::sleep(Duration::from_millis(900)).await;
            "slow page"
        };
        let app = Router::new()
            .route("/", get(|| async { "hello" }))
            .route("/slow", get(slow));
        let idle = Duration::from_millis(300);
        let server = build_server_with_timeout(
            listener,
            DefaultAcceptor::new(),
            std::future::pending(),
            idle,
        );
        tokio::spawn(server.unwrap().serve(app.into_make_service()));
        address
    }

    /// Send `text`, then read until the server closes the connection.
    async fn answer_until_closed(address: SocketAddr, text: &str) -> String {
        let mut visitor = TcpStream::connect(address).await.unwrap();
        visitor.write_all(text.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        let reading = visitor.read_to_end(&mut answer);
        let closed = tokio::time::timeout(Duration::from_secs(5), reading).await;
        assert!(closed.is_ok(), "still open after sending {text:?}");
        String::from_utf8_lossy(&answer).into_owned()
    }

    #[tokio::test]
    async fn silent_connections_are_closed_but_slow_pages_arrive() {
        let address = start();
        // Nothing sent; a request that never ends; and a finished request,
        // after which the connection is kept for a next one that never comes.
        answer_until_closed(address, "").await;
        answer_until_closed(address, "GET / HTTP/1.1\r\nHost: a\r\n").await;
        let answer = answer_until_closed(address, "GET / HTTP/1.1\r\nHost: a\r\n\r\n").await;
        assert!(answer.ends_with("hello"), "{answer}");
        let answer = answer_until_closed(address, "GET /slow HTTP/1.1\r\nHost: a\r\n\r\n").await;
        assert!(answer.ends_with("slow page"), "{answer}");
    }
}
