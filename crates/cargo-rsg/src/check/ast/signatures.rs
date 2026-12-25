//! Production function-signature AST guardrails: `ast.no-string-error`, `ast.no-bool-param`,
//! and `ast.no-impl-into-path`.

use std::collections::HashSet;

use syn::ext::IdentExt as _;
use syn::spanned::Spanned;
use syn::{
    FnArg, GenericArgument, Generics, PatType, PathArguments, ReturnType, Signature, Type,
    TypeParamBound, WherePredicate,
};

use crate::check::ast::aliases::{AliasStack, MAX_ALIAS_DEPTH, unwrap_parens};
use crate::check::source::SourceFileEntry;
use crate::check::types::{Diagnostic, Severity};

/// Run `ast.no-string-error`, `ast.no-bool-param`, and `ast.no-impl-into-path` on a production signature.
pub(super) fn check_function_signature(
    entry: &SourceFileEntry,
    signature: &Signature,
    enclosing_into_path_params: &HashSet<String>,
    aliases: &AliasStack<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    check_no_string_error(entry, signature, aliases, diagnostics);
    check_no_bool_param(entry, signature, aliases, diagnostics);
    check_no_impl_into_path(
        entry,
        signature,
        enclosing_into_path_params,
        aliases,
        diagnostics,
    );
}

/// Collect generic type parameter names in `generics` constrained by `Into<PathBuf>`.
pub(super) fn collect_into_path_params(
    generics: &Generics,
    aliases: &AliasStack<'_>,
) -> HashSet<String> {
    let mut params = HashSet::new();
    let declared: HashSet<String> = generics
        .type_params()
        .map(|param| param.ident.unraw().to_string())
        .collect();

    for param in generics.type_params() {
        if bounds_contain_into_pathbuf(&param.bounds, aliases) {
            params.insert(param.ident.unraw().to_string());
        }
    }

    if let Some(where_clause) = &generics.where_clause {
        for predicate in &where_clause.predicates {
            if let WherePredicate::Type(pred_type) = predicate
                && let Some(name) = single_segment_ident(&pred_type.bounded_ty)
                && declared.contains(&name)
                && bounds_contain_into_pathbuf(&pred_type.bounds, aliases)
            {
                params.insert(name);
            }
        }
    }

    params
}

fn single_segment_ident(type_node: &Type) -> Option<String> {
    let Type::Path(type_path) = unwrap_parens(type_node) else {
        return None;
    };
    if type_path.qself.is_none()
        && type_path.path.leading_colon.is_none()
        && type_path.path.segments.len() == 1
    {
        type_path
            .path
            .segments
            .first()
            .map(|segment| segment.ident.unraw().to_string())
    } else {
        None
    }
}

fn check_no_string_error(
    entry: &SourceFileEntry,
    signature: &Signature,
    aliases: &AliasStack<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let ReturnType::Type(_, return_type) = &signature.output else {
        return;
    };

    let mut violation_lines = Vec::new();
    find_string_error_results(return_type, aliases, 0, &mut violation_lines);
    for line in violation_lines {
        diagnostics.push(Diagnostic {
            rule: "ast.no-string-error".to_owned(),
            severity: Severity::Error,
            path: Some(entry.rel_path.clone()),
            line: Some(line),
            crate_name: Some(entry.crate_name.clone()),
            message: format!(
                "function `{}` returns `Result<_, String>` in production source",
                signature.ident.unraw()
            ),
            help: Some(
                "Define a typed error enum (e.g. with `thiserror::Error`) instead of returning `String` errors."
                    .to_owned(),
            ),
        });
    }
}

fn find_string_error_results(
    type_node: &Type,
    aliases: &AliasStack<'_>,
    depth: usize,
    out_lines: &mut Vec<usize>,
) {
    if depth >= MAX_ALIAS_DEPTH {
        return;
    }

    let type_node = unwrap_parens(type_node);
    if let Type::Path(type_path) = type_node {
        if type_path.qself.is_none() {
            if let Some(last_segment) = type_path.path.segments.last()
                && is_result_path(&type_path.path, aliases)
                && let PathArguments::AngleBracketed(args) = &last_segment.arguments
            {
                let type_args: Vec<&Type> = args
                    .args
                    .iter()
                    .filter_map(|arg| {
                        if let GenericArgument::Type(inner) = arg {
                            Some(inner)
                        } else {
                            None
                        }
                    })
                    .collect();
                if type_args.len() == 2 && is_string_type(type_args[1], aliases, depth + 1) {
                    out_lines.push(type_path.span().start().line);
                    return;
                }
            }

            if let Some(name) = single_segment_ident(type_node)
                && let Some(aliased) = aliases.lookup_type_alias(&name)
            {
                let mut alias_hits = Vec::new();
                find_string_error_results(aliased, aliases, depth + 1, &mut alias_hits);
                if !alias_hits.is_empty() {
                    out_lines.push(type_path.span().start().line);
                    return;
                }
            }
        }

        if let Some(qself) = &type_path.qself {
            find_string_error_results(&qself.ty, aliases, depth + 1, out_lines);
        }
        visit_path_args_for_string_error(&type_path.path, aliases, depth + 1, out_lines);
    } else if let Some(inner) = wrapped_inner_type(type_node) {
        find_string_error_results(inner, aliases, depth + 1, out_lines);
    } else if let Type::Tuple(tuple) = type_node {
        for elem in &tuple.elems {
            find_string_error_results(elem, aliases, depth + 1, out_lines);
        }
    } else if let Type::ImplTrait(impl_trait) = type_node {
        for bound in &impl_trait.bounds {
            if let TypeParamBound::Trait(trait_bound) = bound {
                visit_path_args_for_string_error(&trait_bound.path, aliases, depth + 1, out_lines);
            }
        }
    } else if let Type::TraitObject(trait_obj) = type_node {
        for bound in &trait_obj.bounds {
            if let TypeParamBound::Trait(trait_bound) = bound {
                visit_path_args_for_string_error(&trait_bound.path, aliases, depth + 1, out_lines);
            }
        }
    } else if let Type::BareFn(bare_fn) = type_node
        && let ReturnType::Type(_, output) = &bare_fn.output
    {
        find_string_error_results(output, aliases, depth + 1, out_lines);
    }
}

fn wrapped_inner_type(type_node: &Type) -> Option<&Type> {
    if let Type::Reference(inner) = type_node {
        Some(&inner.elem)
    } else if let Type::Ptr(inner) = type_node {
        Some(&inner.elem)
    } else if let Type::Slice(inner) = type_node {
        Some(&inner.elem)
    } else if let Type::Array(inner) = type_node {
        Some(&inner.elem)
    } else {
        None
    }
}

fn visit_path_args_for_string_error(
    path: &syn::Path,
    aliases: &AliasStack<'_>,
    depth: usize,
    out_lines: &mut Vec<usize>,
) {
    for segment in &path.segments {
        match &segment.arguments {
            PathArguments::None => {}
            PathArguments::AngleBracketed(args) => {
                for arg in &args.args {
                    if let GenericArgument::Type(inner) = arg {
                        find_string_error_results(inner, aliases, depth, out_lines);
                    } else if let GenericArgument::AssocType(assoc) = arg {
                        find_string_error_results(&assoc.ty, aliases, depth, out_lines);
                    }
                }
            }
            PathArguments::Parenthesized(args) => {
                for input in &args.inputs {
                    find_string_error_results(input, aliases, depth, out_lines);
                }
                if let ReturnType::Type(_, output) = &args.output {
                    find_string_error_results(output, aliases, depth, out_lines);
                }
            }
        }
    }
}

/// Any path ending in `Result` counts, so crate aliases such as `crate::Result<T, String>` are
/// caught. The caller requires two type arguments, which excludes `io::Result<T>`.
fn is_result_path(path: &syn::Path, aliases: &AliasStack<'_>) -> bool {
    aliases
        .resolve_path(path)
        .last()
        .is_some_and(|segment| segment == "Result")
}

fn is_string_type(type_node: &Type, aliases: &AliasStack<'_>, depth: usize) -> bool {
    if depth >= MAX_ALIAS_DEPTH {
        return false;
    }
    let Type::Path(type_path) = unwrap_parens(type_node) else {
        return false;
    };
    if type_path.qself.is_some() {
        return false;
    }
    let resolved = aliases.resolve_path(&type_path.path);
    let segments: Vec<&str> = resolved.iter().map(String::as_str).collect();
    if matches!(
        segments.as_slice(),
        ["String"] | ["string", "String"] | ["std" | "alloc", "string", "String"]
    ) {
        return true;
    }
    single_segment_ident(type_node)
        .and_then(|name| aliases.lookup_type_alias(&name))
        .is_some_and(|aliased| is_string_type(aliased, aliases, depth + 1))
}

fn check_no_bool_param(
    entry: &SourceFileEntry,
    signature: &Signature,
    aliases: &AliasStack<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let typed_params: Vec<&PatType> = signature
        .inputs
        .iter()
        .filter_map(|arg| match arg {
            FnArg::Typed(pat_type) => Some(pat_type),
            FnArg::Receiver(_) => None,
        })
        .collect();

    if typed_params.len() < 2 {
        return;
    }

    for pat_type in typed_params {
        if is_bool_type(&pat_type.ty, aliases, 0) {
            diagnostics.push(Diagnostic {
                rule: "ast.no-bool-param".to_owned(),
                severity: Severity::Error,
                path: Some(entry.rel_path.clone()),
                line: Some(pat_type.span().start().line),
                crate_name: Some(entry.crate_name.clone()),
                message: format!(
                    "function `{}` takes a `bool` parameter alongside other parameters in production source",
                    signature.ident.unraw()
                ),
                help: Some(
                    "Replace boolean flag parameters with a descriptive two-variant enum or options struct."
                        .to_owned(),
                ),
            });
        }
    }
}

fn is_bool_type(type_node: &Type, aliases: &AliasStack<'_>, depth: usize) -> bool {
    if depth >= MAX_ALIAS_DEPTH {
        return false;
    }
    let type_node = unwrap_parens(type_node);
    if let Type::Reference(reference) = type_node {
        return is_bool_type(&reference.elem, aliases, depth + 1);
    }
    let Type::Path(type_path) = type_node else {
        return false;
    };
    if type_path.qself.is_some() {
        return false;
    }
    let resolved = aliases.resolve_path(&type_path.path);
    let segments: Vec<&str> = resolved.iter().map(String::as_str).collect();
    if matches!(
        segments.as_slice(),
        ["bool"] | ["primitive", "bool"] | ["std" | "core", "primitive", "bool"]
    ) {
        return true;
    }
    single_segment_ident(type_node)
        .and_then(|name| aliases.lookup_type_alias(&name))
        .is_some_and(|aliased| is_bool_type(aliased, aliases, depth + 1))
}

fn check_no_impl_into_path(
    entry: &SourceFileEntry,
    signature: &Signature,
    enclosing_into_path_params: &HashSet<String>,
    aliases: &AliasStack<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut fn_into_path_params = collect_into_path_params(&signature.generics, aliases);
    fn_into_path_params.extend(enclosing_into_path_params.iter().cloned());

    for arg in &signature.inputs {
        let FnArg::Typed(pat_type) = arg else {
            continue;
        };

        let mut violation_lines = Vec::new();
        find_impl_into_path(&pat_type.ty, aliases, &mut violation_lines);
        if violation_lines.is_empty()
            && !fn_into_path_params.is_empty()
            && type_mentions_any_param(&pat_type.ty, &fn_into_path_params)
        {
            violation_lines.push(pat_type.span().start().line);
        }

        for line in violation_lines {
            diagnostics.push(Diagnostic {
                rule: "ast.no-impl-into-path".to_owned(),
                severity: Severity::Error,
                path: Some(entry.rel_path.clone()),
                line: Some(line),
                crate_name: Some(entry.crate_name.clone()),
                message: format!(
                    "function `{}` takes an `impl Into<PathBuf>` parameter in production source",
                    signature.ident.unraw()
                ),
                help: Some(
                    "Accept `&Path` (for borrowed paths) or `PathBuf` (for owned paths) instead of `impl Into<PathBuf>`."
                        .to_owned(),
                ),
            });
        }
    }
}

fn find_impl_into_path(type_node: &Type, aliases: &AliasStack<'_>, out_lines: &mut Vec<usize>) {
    let type_node = unwrap_parens(type_node);
    if let Type::ImplTrait(impl_trait) = type_node {
        if bounds_contain_into_pathbuf(&impl_trait.bounds, aliases) {
            out_lines.push(impl_trait.span().start().line);
        }
    } else if let Type::Path(type_path) = type_node {
        for segment in &type_path.path.segments {
            if let PathArguments::AngleBracketed(args) = &segment.arguments {
                for arg in &args.args {
                    if let GenericArgument::Type(inner) = arg {
                        find_impl_into_path(inner, aliases, out_lines);
                    }
                }
            }
        }
    } else if let Some(inner) = wrapped_inner_type(type_node) {
        find_impl_into_path(inner, aliases, out_lines);
    } else if let Type::Tuple(tuple) = type_node {
        for elem in &tuple.elems {
            find_impl_into_path(elem, aliases, out_lines);
        }
    }
}

fn bounds_contain_into_pathbuf(
    bounds: &syn::punctuated::Punctuated<TypeParamBound, syn::Token![+]>,
    aliases: &AliasStack<'_>,
) -> bool {
    bounds.iter().any(|bound| {
        let TypeParamBound::Trait(trait_bound) = bound else {
            return false;
        };
        let resolved = aliases.resolve_path(&trait_bound.path);
        let segments: Vec<&str> = resolved.iter().map(String::as_str).collect();
        if !matches!(
            segments.as_slice(),
            ["Into"] | ["convert", "Into"] | ["std" | "core", "convert", "Into"]
        ) {
            return false;
        }
        let Some(last_segment) = trait_bound.path.segments.last() else {
            return false;
        };
        let PathArguments::AngleBracketed(args) = &last_segment.arguments else {
            return false;
        };
        let type_args: Vec<&Type> = args
            .args
            .iter()
            .filter_map(|arg| {
                if let GenericArgument::Type(inner) = arg {
                    Some(inner)
                } else {
                    None
                }
            })
            .collect();
        type_args.len() == 1 && is_pathbuf_type(type_args[0], aliases, 0)
    })
}

fn is_pathbuf_type(type_node: &Type, aliases: &AliasStack<'_>, depth: usize) -> bool {
    if depth >= MAX_ALIAS_DEPTH {
        return false;
    }
    let Type::Path(type_path) = unwrap_parens(type_node) else {
        return false;
    };
    if type_path.qself.is_some() {
        return false;
    }
    let resolved = aliases.resolve_path(&type_path.path);
    let segments: Vec<&str> = resolved.iter().map(String::as_str).collect();
    if matches!(
        segments.as_slice(),
        ["PathBuf"] | ["path", "PathBuf"] | ["std", "path", "PathBuf"]
    ) {
        return true;
    }
    single_segment_ident(type_node)
        .and_then(|name| aliases.lookup_type_alias(&name))
        .is_some_and(|aliased| is_pathbuf_type(aliased, aliases, depth + 1))
}

fn type_mentions_any_param(type_node: &Type, params: &HashSet<String>) -> bool {
    let type_node = unwrap_parens(type_node);
    if let Type::Path(type_path) = type_node {
        if single_segment_ident(type_node).is_some_and(|name| params.contains(&name)) {
            return true;
        }
        type_path.path.segments.iter().any(|segment| match &segment.arguments {
            PathArguments::None => false,
            PathArguments::AngleBracketed(args) => args.args.iter().any(|arg| {
                if let GenericArgument::Type(inner) = arg {
                    type_mentions_any_param(inner, params)
                } else if let GenericArgument::AssocType(assoc) = arg {
                    type_mentions_any_param(&assoc.ty, params)
                } else {
                    false
                }
            }),
            PathArguments::Parenthesized(args) => {
                args.inputs
                    .iter()
                    .any(|input| type_mentions_any_param(input, params))
                    || matches!(&args.output, ReturnType::Type(_, out) if type_mentions_any_param(out, params))
            }
        })
    } else if let Some(inner) = wrapped_inner_type(type_node) {
        type_mentions_any_param(inner, params)
    } else if let Type::Tuple(tuple) = type_node {
        tuple
            .elems
            .iter()
            .any(|elem| type_mentions_any_param(elem, params))
    } else {
        false
    }
}
