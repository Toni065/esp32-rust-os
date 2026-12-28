//! Embedded offline dashboard.
//!
//! The markup lives in `assets/index.html` instead of a Rust raw string so it
//! keeps HTML/JS highlighting and linting. `include_str!` embeds it at compile
//! time: no runtime cost and no build-script change (rustc tracks the include).
pub const INDEX_HTML: &str = include_str!("../assets/index.html");
