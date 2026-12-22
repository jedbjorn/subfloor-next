//! This computer's own server knows its owner by the token in its state
//! folder. The client sends that token only to the server's own loopback
//! address and trades it for a one-use link, for its webview or for a page
//! that opens in the system browser. No other server ever sees it.
use super::Url;
use reqwest::{Client, RequestBuilder};
use std::{env, fs, path::PathBuf};

fn state() -> Option<PathBuf> {
    let dir = |key: &str| {
        env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    dir("SF_STATE").or_else(|| {
        dir("XDG_STATE_HOME")
            .or_else(|| dir("HOME").map(|h| h.join(".local/state")))
            .map(|d| d.join("subfloor-next"))
    })
}

fn token(server: &Url) -> Option<String> {
    let state = state()?;
    let port = env::var("SF_PORT")
        .ok()
        .or_else(|| fs::read_to_string(state.join("port")).ok())
        .and_then(|port| port.trim().parse().ok())
        .unwrap_or(39170);
    if !own(server, port) {
        return None;
    }
    let token = fs::read_to_string(state.join("owner/token")).ok()?;
    let token = token.trim();
    (token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())).then(|| token.to_owned())
}

pub(super) fn own(server: &Url, port: u16) -> bool {
    server.scheme() == "http"
        && matches!(server.host_str(), Some("127.0.0.1" | "localhost"))
        && server.port_or_known_default() == Some(port)
}

/// The same request, as the owner when it goes to this computer's server.
pub(super) fn authorize(request: RequestBuilder, server: &Url) -> RequestBuilder {
    match token(server) {
        Some(token) => request.bearer_auth(token),
        None => request,
    }
}

async fn link(client: &Client, server: &Url, body: serde_json::Value) -> Option<Url> {
    let request = client
        .post(server.join("api/local/link").ok()?)
        .bearer_auth(token(server)?)
        .header("content-type", "application/json")
        .body(body.to_string());
    let reply = request.send().await.ok()?.error_for_status().ok()?;
    let reply: serde_json::Value = serde_json::from_slice(&reply.bytes().await.ok()?).ok()?;
    Url::parse(reply["url"].as_str()?).ok()
}

/// Where the webview enters a server: signed in on this computer's own.
pub(super) async fn entry(client: &Client, server: &Url) -> Url {
    let link = link(client, server, serde_json::json!({"desktop":true})).await;
    // Stay on the origin the navigation policy expects.
    link.and_then(|link| server.join(&format!("open?{}", link.query()?)).ok())
        .unwrap_or_else(|| server.clone())
}

/// A page of the server for the system browser, which has its own sign-in.
pub(super) async fn page(client: &Client, server: &Url, page: &Url) -> Url {
    if page.origin() != server.origin() {
        return page.clone();
    }
    let next = match page.query() {
        Some(query) => format!("{}?{query}", page.path()),
        None => page.path().to_owned(),
    };
    link(client, server, serde_json::json!({"next":next}))
        .await
        .unwrap_or_else(|| page.clone())
}
