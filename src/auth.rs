use crate::{Api, App, denied};
use axum::{
    extract::{Request, State},
    http::StatusCode,
    http::{HeaderValue, Method, header},
    middleware::Next,
    response::{Html, IntoResponse, Response},
};

// Enabling or changing the Serve login must not strand existing projects.
pub const LOCAL: &str = "local";

#[derive(Clone)]
pub struct Operator(pub String);
#[derive(Clone, Copy)]
pub struct LocalConnection(pub bool);

pub async fn permitted(app: &App, login: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM members WHERE login=$1)
                        OR EXISTS(SELECT FROM project_invitations WHERE login=$1)",
    )
    .bind(login)
    .fetch_one(&app.db)
    .await
}

fn unavailable(req: &Request) -> Api<Response> {
    if req.method() != Method::GET || req.uri().path() != "/" {
        return Err(denied());
    }
    Ok((StatusCode::FORBIDDEN, [
        (header::CACHE_CONTROL,"no-store"),
        (header::CONTENT_SECURITY_POLICY,"default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'"),
        (header::REFERRER_POLICY,"no-referrer")
    ], Html(include_str!("access.html"))).into_response())
}

// Only the private Unix socket is a proxy target. Never elevate a forwarded
// login (or a forwarded request without one) to the loopback owner.
pub async fn identify(
    State((app, proxy)): State<(App, bool)>,
    mut req: Request,
    next: Next,
) -> Api<Response> {
    let headers = req.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(denied)?;
    let (login, scheme, host) = if proxy {
        let access = app.access();
        // Tailscale Serve sets Host to "localhost" for a Unix socket and
        // reports the name the visitor used in X-Forwarded-Host. Never accept
        // more than one.
        let mut forwarded = headers.get_all("x-forwarded-host").iter();
        let host = match (forwarded.next(), forwarded.next()) {
            (None, _) => host,
            (Some(name), None) => name.to_str().map_err(|_| denied())?,
            _ => return Err(denied()),
        };
        if access.host.as_deref() != Some(host) {
            return Err(denied());
        }
        let Some(login) = headers
            .get("tailscale-user-login")
            .and_then(|v| v.to_str().ok())
        else {
            return unavailable(&req);
        };
        if login == LOCAL || (login != access.owner && !permitted(&app, login).await?) {
            return unavailable(&req);
        }
        (
            if login == access.owner {
                LOCAL.to_owned()
            } else {
                login.to_owned()
            },
            "https",
            host,
        )
    } else {
        if !["127.0.0.1", "localhost"]
            .iter()
            .any(|h| host == format!("{h}:{}", app.cfg.port))
            || [
                "x-forwarded-for",
                "x-forwarded-host",
                "x-forwarded-proto",
                "forwarded",
                "tailscale-user-login",
            ]
            .iter()
            .any(|h| headers.contains_key(*h))
        {
            return Err(denied());
        }
        (LOCAL.to_owned(), "http", host)
    };
    if let Some(origin) = headers.get(header::ORIGIN)
        && *origin != format!("{scheme}://{host}")
    {
        return Err(denied());
    }
    if headers
        .get("sec-fetch-site")
        .is_some_and(|s| s == "cross-site")
        && headers
            .get("sec-fetch-mode")
            .is_none_or(|s| s != "navigate")
    {
        return Err(denied());
    }
    if req.method() == Method::POST
        && !headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.split(';').next() == Some("application/json"))
    {
        return Err(denied());
    }
    req.extensions_mut().insert(Operator(login));
    req.extensions_mut().insert(LocalConnection(!proxy));
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.entry(header::CONTENT_SECURITY_POLICY).or_insert(HeaderValue::from_static(
        "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'"));
    Ok(res)
}
