//! Per-file driver for the AST guardrails: rule scoping, large-file hints, and suppression audits.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;

use syn::visit::Visit;

use crate::baselines::Profile;
use crate::check::ast::dyn_trait::{is_path_allowed_dyn_trait, normalize_allowed_dyn_paths};
use crate::check::ast::structure::{
    LARGE_FILE_LINE_THRESHOLD, check_logic_free_parent, count_production_lines,
    is_out_dir_include_file,
};
use crate::check::ast::suppressions::check_crate_root_suppressions;
use crate::check::ast::test_branch::TestArms;
use crate::check::ast::test_root::check_test_root;
use crate::check::ast::visitor::{AstVisitor, ProdRuleScope};
use crate::check::source::SourceFileEntry;
use crate::check::types::{CheckError, Diagnostic, LargeFileHint, Severity, SuppressionAudit};
use crate::workspace::WorkspaceInfo;

/// Run AST guardrails, collect the suppression audit, and record large-file hints.
pub(crate) fn check_ast_and_audit(
    ws: &WorkspaceInfo,
    files: &[SourceFileEntry],
    test_support_crates: &HashSet<String>,
    no_dyn_trait_crates: &HashSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(SuppressionAudit, Vec<LargeFileHint>), CheckError> {
    let ctx = AstCheckContext {
        allow_ignored: ws
            .metadata
            .allow_ignored_tests
            .iter()
            .map(String::as_str)
            .collect(),
        no_dyn_trait_crates,
        allowed_dyn_paths: normalize_allowed_dyn_paths(
            ws.metadata
                .allow_dyn_trait
                .iter()
                .map(|entry| entry.path.as_str()),
        ),
    };
    let mut audit = SuppressionAudit::default();
    let mut large_files = Vec::new();
    let mut first_async_sites: BTreeMap<String, (PathBuf, usize)> = BTreeMap::new();
    let mut test_arms = TestArms::default();

    for entry in files {
        check_source_file(
            entry,
            &ctx,
            diagnostics,
            &mut audit,
            &mut large_files,
            &mut first_async_sites,
            &mut test_arms,
        )?;
    }

    test_arms.report(diagnostics);
    emit_async_profile_diagnostics(ws, test_support_crates, first_async_sites, diagnostics);
    audit.production.sort();
    audit.test.sort();
    large_files.sort();
    Ok((audit, large_files))
}

struct AstCheckContext<'a> {
    allow_ignored: HashSet<&'a str>,
    no_dyn_trait_crates: &'a HashSet<String>,
    allowed_dyn_paths: Vec<PathBuf>,
}

fn check_source_file(
    entry: &SourceFileEntry,
    ctx: &AstCheckContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
    audit: &mut SuppressionAudit,
    large_files: &mut Vec<LargeFileHint>,
    first_async_sites: &mut BTreeMap<String, (PathBuf, usize)>,
    test_arms: &mut TestArms,
) -> Result<(), CheckError> {
    let content = fs::read_to_string(&entry.abs_path).map_err(|source| CheckError::Io {
        path: entry.abs_path.clone(),
        source,
    })?;

    let syntax = match syn::parse_file(&content) {
        Ok(file) => file,
        Err(err) => {
            diagnostics.push(Diagnostic {
                rule: "ast.parse-error".to_owned(),
                severity: Severity::Error,
                path: Some(entry.rel_path.clone()),
                line: Some(err.span().start().line),
                crate_name: Some(entry.crate_name.clone()),
                message: format!("failed to parse Rust syntax: {err}"),
                help: None,
            });
            return Ok(());
        }
    };

    if is_out_dir_include_file(&syntax) {
        return Ok(());
    }

    if entry.async_only {
        let mut visitor = AstVisitor::new(
            entry,
            &ctx.allow_ignored,
            ProdRuleScope::Disabled,
            diagnostics,
            audit,
            first_async_sites,
            test_arms,
        );
        visitor.visit_file(&syntax);
        return Ok(());
    }

    if !entry.is_test_tree {
        let line_count = count_production_lines(&content, &syntax);
        if line_count > LARGE_FILE_LINE_THRESHOLD {
            large_files.push(LargeFileHint {
                path: entry.rel_path.clone(),
                crate_name: entry.crate_name.clone(),
                lines: line_count,
            });
        }
    }

    check_logic_free_parent(entry, &syntax, diagnostics);
    check_crate_root_suppressions(entry, &syntax, diagnostics);
    check_test_root(entry, &syntax, diagnostics);

    let enforce_prod_rules = !entry.is_test_tree && !entry.prod_crates.is_empty();
    let enforce_no_dyn = enforce_prod_rules
        && entry
            .prod_crates
            .iter()
            .any(|name| ctx.no_dyn_trait_crates.contains(name))
        && !is_path_allowed_dyn_trait(&entry.rel_path, &ctx.allowed_dyn_paths);
    let prod_scope = if !enforce_prod_rules {
        ProdRuleScope::Disabled
    } else if enforce_no_dyn {
        ProdRuleScope::Full
    } else {
        ProdRuleScope::SignaturesOnly
    };

    let mut visitor = AstVisitor::new(
        entry,
        &ctx.allow_ignored,
        prod_scope,
        diagnostics,
        audit,
        first_async_sites,
        test_arms,
    );
    visitor.read_comments(&content);
    visitor.visit_file(&syntax);
    Ok(())
}

fn emit_async_profile_diagnostics(
    ws: &WorkspaceInfo,
    test_support_crates: &HashSet<String>,
    first_async_sites: BTreeMap<String, (PathBuf, usize)>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let crates_requiring_async: HashSet<&str> = ws
        .members
        .iter()
        .filter(|member| {
            !member.is_exempt
                && !member.profiles.contains(&Profile::Async)
                && !test_support_crates.contains(&member.name)
        })
        .map(|member| member.name.as_str())
        .collect();

    for (crate_name, (path, line)) in first_async_sites {
        if crates_requiring_async.contains(crate_name.as_str()) {
            diagnostics.push(Diagnostic {
                rule: "profile.async-required".to_owned(),
                severity: Severity::Error,
                path: Some(path),
                line: Some(line),
                crate_name: Some(crate_name.clone()),
                message: format!(
                    "crate `{crate_name}` uses `async fn` or `async` blocks in production code without declaring the `async` Domain Profile"
                ),
                help: Some(
                    "Add `\"async\"` to `[package.metadata.rust-style-guide].profiles` and run `cargo rsg sync`, or keep the crate synchronous."
                        .to_owned(),
                ),
            });
        }
    }
}

/// Run an audit-only AST suppression scan over exempt crate source files.
///
/// Emits zero Stage 1 diagnostics and does not record large-file hints.
pub(crate) fn audit_exempt_suppressions(
    files: &[SourceFileEntry],
    audit: &mut SuppressionAudit,
) -> Result<(), CheckError> {
    let allow_ignored = HashSet::new();
    let mut scratch = SuppressionAudit::default();
    let mut discarded_diagnostics = Vec::new();
    let mut discarded_async_sites = BTreeMap::new();
    let mut discarded_arms = TestArms::default();

    for entry in files {
        let content = fs::read_to_string(&entry.abs_path).map_err(|source| CheckError::Io {
            path: entry.abs_path.clone(),
            source,
        })?;

        let Ok(syntax) = syn::parse_file(&content) else {
            continue;
        };

        if is_out_dir_include_file(&syntax) {
            continue;
        }

        let mut visitor = AstVisitor::new(
            entry,
            &allow_ignored,
            ProdRuleScope::Disabled,
            &mut discarded_diagnostics,
            &mut scratch,
            &mut discarded_async_sites,
            &mut discarded_arms,
        );
        visitor.visit_file(&syntax);
    }

    scratch.production.sort();
    scratch.test.sort();
    audit.exempt_production = scratch.production;
    audit.exempt_test = scratch.test;
    Ok(())
}
