//! Configuration-integrity checks for `cargo rsg check`.

mod clippy;
mod driver;
mod lints;
mod metadata;
mod rustfmt;
mod toolchain;
mod version;

pub(crate) use clippy::verify_clippy_file;
pub(crate) use driver::check_configs;
pub(crate) use metadata::normalize_workspace_rel_path;
