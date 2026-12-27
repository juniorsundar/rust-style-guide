//! Single consolidated offline integration test target for `cargo-rsg`.

#![cfg(test)]

mod check_ast_naming_audit;
mod check_cfg_attr_ignore;
mod check_cfg_attr_suppressions;
mod check_config_manifest;
mod check_custom_sources;
mod check_deny_and_clippy_checks;
mod check_discards;
mod check_exempt_ratchet;
mod check_module_reachability;
mod check_one_way_ast;
mod check_one_way_lints_and_publish;
mod check_pipeline;
mod check_test_branches;
mod check_test_only_children;
mod contract;
mod discovery;
mod init_sync;
mod negative_lints;
mod positive_showcase;
mod repo_integrity;
mod support;
