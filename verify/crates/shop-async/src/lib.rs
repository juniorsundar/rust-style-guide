//! Executor-agnostic async job helpers built on `shop-core`.

// rsg:profile-begin
#![deny(
    missing_docs,
    missing_debug_implementations,
    unreachable_pub,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::exit,
    clippy::large_futures
)]
// rsg:profile-end

pub mod jobs;
