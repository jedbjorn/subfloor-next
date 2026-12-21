//! Platform-wide research: one owner module. Settings choose where research
//! gets the web from; later parts add the tools and the runs.
pub(crate) mod settings;

pub fn routes() -> axum::Router<crate::App> {
    settings::routes()
}
