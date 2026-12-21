//! Platform-wide research: the daemon's own web tools and the egress path
//! for sandboxed harnesses. Later slices wire these into runs and routes.
// Not wired into any runner or route until the run-lifecycle slice.
#![allow(dead_code)]

pub mod egress;
pub mod mcp;
pub mod net;
pub mod web;
