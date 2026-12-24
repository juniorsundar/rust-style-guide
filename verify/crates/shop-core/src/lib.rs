//! Core domain types, typed errors, and isolated FFI buffer wrapper.

// rsg:profile-begin
#![deny(
    missing_docs,
    missing_debug_implementations,
    unreachable_pub,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::exit
)]
// rsg:profile-end

pub mod ffi_buf;
pub mod orders;
