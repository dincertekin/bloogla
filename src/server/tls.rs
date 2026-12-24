//! Built-in HTTPS with automatic Let's Encrypt certificates.
//!
//! Certificates are requested with the TLS-ALPN-01 challenge on the HTTPS port
//! (so port 443 must be reachable from the internet), renewed automatically,
//! and cached in `data/acme/`. Plain HTTP on port 80 redirects to HTTPS.

use std::future::Future;
use std::net::SocketAddr;

use axum::Router;
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum_server::accept::DefaultAcceptor;
use futures_util::StreamExt;
use rustls_acme::AcmeConfig;
use rustls_acme::caches::DirCache;

use super::connections;
use crate::app::config::TlsConfig;

pub const CERT_CACHE_DIR: &str = "data/acme";

/// Serve `app` over HTTPS on `listener` until `shutdown` resolves. `ready`
/// runs once the HTTP redirect is listening too (it shows the start screen).
pub async fn serve(
    app: Router,
    listener: std::net::TcpListener,
    tls: &TlsConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
    ready: impl FnOnce(),
) -> Result<(), Box<dyn std::error::Error>> {
    let addr = listener.local_addr()?;
    if addr.port() != 443 {
        tracing::warn!(
            "HTTPS is on port {}; Let's Encrypt validates on port 443, so forward 443 to it",
            addr.port()
        );
    }

    let mut acme = AcmeConfig::new(tls.domains.clone())
        .contact(tls.email.iter().map(|e| format!("mailto:{e}")))
        .cache(DirCache::new(CERT_CACHE_DIR))
        .directory_lets_encrypt(!tls.staging)
        .state();
    let acceptor = acme.axum_acceptor(acme.default_rustls_config());

    tokio::spawn(async move {
        while let Some(event) = acme.next().await {
            match event {
                Ok(ok) => tracing::info!("HTTPS certificate: {ok:?}"),
                Err(err) => tracing::error!("HTTPS certificate error: {err:?}"),
            }
        }
    });

    spawn_http_redirect(
        SocketAddr::new(addr.ip(), tls.http_port),
        tls.domains.clone(),
    )?;

    tracing::info!(
        "Serving HTTPS on {addr} for {} (certificates in {CERT_CACHE_DIR}/)",
        tls.domains.join(", ")
    );
    ready();
    connections::build_server(listener, acceptor, shutdown)?
        .serve(app.into_make_service_with_connect_info::<SocketAddr>())
        .await?;
    Ok(())
}

/// Answer plain HTTP with a permanent redirect to the HTTPS version.
fn spawn_http_redirect(
    addr: SocketAddr,
    domains: Vec<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let never = std::future::pending();
    let server = connections::build_server(super::listen(addr)?, DefaultAcceptor::new(), never)?;

    let redirect = Router::new().fallback(move |req: Request| {
        let domains = domains.clone();
        async move { https_redirect(&req, &domains) }
    });

    tokio::spawn(async move {
        if let Err(e) = server.serve(redirect.into_make_service()).await {
            tracing::error!("HTTP redirect server stopped: {e}");
        }
    });
    tracing::info!("Redirecting HTTP on {addr} to HTTPS");
    Ok(())
}

/// Only configured domains are redirected to, so this can't be used as an open redirect.
fn https_redirect(req: &Request, domains: &[String]) -> Response {
    let requested = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map(|h| h.split(':').next().unwrap_or(h).to_ascii_lowercase());
    let host = requested
        .filter(|h| domains.contains(h))
        .unwrap_or_else(|| domains[0].clone());

    let path = req
        .uri()
        .path_and_query()
        .map_or("/", axum::http::uri::PathAndQuery::as_str);
    if !path.starts_with('/') {
        return StatusCode::BAD_REQUEST.into_response();
    }
    Redirect::permanent(&format!("https://{host}{path}")).into_response()
}

#[cfg(test)]
mod tests {
    use super::https_redirect;
    use axum::body::Body;
    use axum::http::{Request, header};

    fn location(host: &str, uri: &str) -> String {
        let req = Request::builder()
            .uri(uri)
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        let domains = vec!["example.com".to_string(), "www.example.com".to_string()];
        https_redirect(&req, &domains).headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn redirects_only_to_configured_domains() {
        assert_eq!(
            location("www.example.com", "/post/a?x=1"),
            "https://www.example.com/post/a?x=1"
        );
        assert_eq!(location("example.com:80", "/"), "https://example.com/");
        assert_eq!(location("evil.com", "/login"), "https://example.com/login");
    }
}
