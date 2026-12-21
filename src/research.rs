//! Platform-wide research: one owner module. Settings choose where research
//! gets the web from; the web tools and the egress path for sandboxed
//! harnesses follow, and later parts add the runs.
pub(crate) mod settings;

// Not wired into any runner or route until the run-lifecycle slice.
#[allow(dead_code)]
pub mod egress;
#[allow(dead_code)]
pub mod mcp;
#[allow(dead_code)]
pub mod net;
#[allow(dead_code)]
pub mod web;

pub fn routes() -> axum::Router<crate::App> {
    settings::routes()
}
