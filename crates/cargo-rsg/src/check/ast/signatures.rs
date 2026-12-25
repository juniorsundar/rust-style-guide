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
    sig: &Signature,
    enclosing_into_path_params: &HashSet<String>,
    aliases: &AliasStack<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    check_no_string_error(entry, sig, aliases, diagnostics);
    check_no_bool_param(entry, sig, aliases, diagnostics);
    check_no_impl_into_path(entry, sig, enclosing_into_path_params, aliases, diagnostics);
}

/// Collect generic type parameter names in `generics` constrained by `Into<PathBuf>`.
pub(super) fn collect_into_path_params(
    generics: &Generics,
    aliases: &AliasStack<'_>,
) -> HashSet<String> {
    let mut params = HashSet::new();
    let declared_type_params: HashSet<String> = generics
        .type_params()
        .map(|tp| tp.ident.unraw().to_string())
        .collect();

    for tp in generics.type_params() {
        if bounds_contain_into_pathbuf(&tp.bounds, aliases) {
            params.insert(tp.ident.unraw().to_string());
        }
    }

    if let Some(where_clause) = &generics.where_clause {
        for predicate in &where_clause.predicates {
            if let WherePredicate::Type(pred_type) = predicate
                && let Type::Path(tp) = unwrap_parens(&pred_type.bounded_ty)
                && tp.qself.is_none()
                && tp.path.leading_colon.is_none()
                && tp.path.segments.len() == 1
                && let Some(seg) = tp.path.segments.first()
            {
                let name = seg.ident.unraw().to_string();
                if declared_type_params.contains(&name)
                    && bounds_contain_into_pathbuf(&pred_type.bounds, aliases)
                {
                    params.insert(name);
                }
            }
        }
    }

    params
}

fn check_no_string_error(
    entry: &SourceFileEntry,
    sig: &Signature,
    aliases: &AliasStack<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let ReturnType::Type(_, ret_ty) = &sig.output else {
        return;
    };

    let mut violation_lines = Vec::new();
    find_string_error_results(ret_ty, aliases, 0, &mut violation_lines);
    for line in violation_lines {
        diagnostics.push(Diagnostic {
            rule: "ast.no-string-error".to_owned(),
            severity: Severity::Error,
            path: Some(entry.rel_path.clone()),
            line: Some(line),
            crate_name: Some(entry.crate_name.clone()),
            message: format!(
                "function `{}` returns `Result<_, String>` in production source",
                sig.ident.unraw()
            ),
            help: Some(
                "Define a typed error enum (e.g. with `thiserror::Error`) instead of returning `String` errors."
                    .to_owned(),
            ),
        });
    }
}

fn find_string_error_results(
    ty: &Type,
    aliases: &AliasStack<'_>,
    depth: usize,
    out_lines: &mut Vec<usize>,
) {
    if depth >= MAX_ALIAS_DEPTH {
        return;
    }

    let ty = unwrap_parens(ty);
    if let Type::Path(type_path) = ty {
        if type_path.qself.is_none() {
            if let Some(last_seg) = type_path.path.segments.last()
                && is_result_path(&type_path.path, aliases)
                && let PathArguments::AngleBracketed(args) = &last_seg.arguments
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

            // Expand single-segment in-file `type` aliases (e.g. `type MyRes<T> = Result<T, String>`).
            if type_path.path.leading_colon.is_none()
                && type_path.path.segments.len() == 1
                && let Some(seg) = type_path.path.segments.first()
            {
                let name = seg.ident.unraw().to_string();
                if let Some(aliased) = aliases.lookup_type_alias(&name) {
                    let mut alias_hits = Vec::new();
                    find_string_error_results(aliased, aliases, depth + 1, &mut alias_hits);
                    if !alias_hits.is_empty() {
                        out_lines.push(type_path.span().start().line);
                        return;
                    }
                }
            }
        }

        if let Some(qself) = &type_path.qself {
            find_string_error_results(&qself.ty, aliases, depth + 1, out_lines);
        }
        visit_path_args_for_string_error(&type_path.path, aliases, depth + 1, out_lines);
    } else if let Type::Reference(ty_ref) = ty {
        find_string_error_results(&ty_ref.elem, aliases, depth + 1, out_lines);
    } else if let Type::Ptr(ty_ptr) = ty {
        find_string_error_results(&ty_ptr.elem, aliases, depth + 1, out_lines);
    } else if let Type::Slice(ty_slice) = ty {
        find_string_error_results(&ty_slice.elem, aliases, depth + 1, out_lines);
    } else if let Type::Array(ty_array) = ty {
        find_string_error_results(&ty_array.elem, aliases, depth + 1, out_lines);
    } else if let Type::Tuple(ty_tuple) = ty {
        for elem in &ty_tuple.elems {
            find_string_error_results(elem, aliases, depth + 1, out_lines);
        }
    } else if let Type::ImplTrait(impl_trait) = ty {
        for bound in &impl_trait.bounds {
            if let TypeParamBound::Trait(trait_bound) = bound {
                visit_path_args_for_string_error(&trait_bound.path, aliases, depth + 1, out_lines);
            }
        }
    } else if let Type::TraitObject(trait_obj) = ty {
        for bound in &trait_obj.bounds {
            if let TypeParamBound::Trait(trait_bound) = bound {
                visit_path_args_for_string_error(&trait_bound.path, aliases, depth + 1, out_lines);
            }
        }
    } else if let Type::BareFn(bare_fn) = ty
        && let ReturnType::Type(_, output) = &bare_fn.output
    {
        find_string_error_results(output, aliases, depth + 1, out_lines);
    }
}

fn visit_path_args_for_string_error(
    path: &syn::Path,
    aliases: &AliasStack<'_>,
    depth: usize,
    out_lines: &mut Vec<usize>,
) {
    for seg in &path.segments {
        match &seg.arguments {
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

fn is_result_path(path: &syn::Path, aliases: &AliasStack<'_>) -> bool {
    let resolved = aliases.resolve_path(path);
    let segs: Vec<&str> = resolved.iter().map(String::as_str).collect();
    matches!(
        segs.as_slice(),
        ["Result"] | ["result", "Result"] | ["std" | "core", "result", "Result"]
    )
}

fn is_string_type(ty: &Type, aliases: &AliasStack<'_>, depth: usize) -> bool {
    if depth >= MAX_ALIAS_DEPTH {
        return false;
    }
    let Type::Path(tp) = unwrap_parens(ty) else {
        return false;
    };
    if tp.qself.is_some() {
        return false;
    }
    let resolved = aliases.resolve_path(&tp.path);
    let segs: Vec<&str> = resolved.iter().map(String::as_str).collect();
    if matches!(
        segs.as_slice(),
        ["String"] | ["string", "String"] | ["std" | "alloc", "string", "String"]
    ) {
        return true;
    }
    if tp.path.leading_colon.is_none()
        && tp.path.segments.len() == 1
        && let Some(seg) = tp.path.segments.first()
    {
        let name = seg.ident.unraw().to_string();
        if let Some(aliased) = aliases.lookup_type_alias(&name) {
            return is_string_type(aliased, aliases, depth + 1);
        }
    }
    false
}

fn check_no_bool_param(
    entry: &SourceFileEntry,
    sig: &Signature,
    aliases: &AliasStack<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let typed_params: Vec<&PatType> = sig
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
                    sig.ident.unraw()
                ),
                help: Some(
                    "Replace boolean flag parameters with a descriptive two-variant enum or options struct."
                        .to_owned(),
                ),
            });
        }
    }
}

fn is_bool_type(ty: &Type, aliases: &AliasStack<'_>, depth: usize) -> bool {
    if depth >= MAX_ALIAS_DEPTH {
        return false;
    }
    let ty = unwrap_parens(ty);
    if let Type::Reference(ty_ref) = ty {
        return is_bool_type(&ty_ref.elem, aliases, depth + 1);
    }
    let Type::Path(tp) = ty else {
        return false;
    };
    if tp.qself.is_some() {
        return false;
    }
    let resolved = aliases.resolve_path(&tp.path);
    let segs: Vec<&str> = resolved.iter().map(String::as_str).collect();
    if matches!(
        segs.as_slice(),
        ["bool"] | ["primitive", "bool"] | ["std" | "core", "primitive", "bool"]
    ) {
        return true;
    }
    if tp.path.leading_colon.is_none()
        && tp.path.segments.len() == 1
        && let Some(seg) = tp.path.segments.first()
    {
        let name = seg.ident.unraw().to_string();
        if let Some(aliased) = aliases.lookup_type_alias(&name) {
            return is_bool_type(aliased, aliases, depth + 1);
        }
    }
    false
}

fn check_no_impl_into_path(
    entry: &SourceFileEntry,
    sig: &Signature,
    enclosing_into_path_params: &HashSet<String>,
    aliases: &AliasStack<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut fn_into_path_params = collect_into_path_params(&sig.generics, aliases);
    fn_into_path_params.extend(enclosing_into_path_params.iter().cloned());

    for arg in &sig.inputs {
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
                    sig.ident.unraw()
                ),
                help: Some(
                    "Accept `&Path` (for borrowed paths) or `PathBuf` (for owned paths) instead of `impl Into<PathBuf>`."
                        .to_owned(),
                ),
            });
        }
    }
}

fn find_impl_into_path(ty: &Type, aliases: &AliasStack<'_>, out_lines: &mut Vec<usize>) {
    let ty = unwrap_parens(ty);
    if let Type::ImplTrait(impl_trait) = ty {
        if bounds_contain_into_pathbuf(&impl_trait.bounds, aliases) {
            out_lines.push(impl_trait.span().start().line);
        }
    } else if let Type::Path(tp) = ty {
        for seg in &tp.path.segments {
            if let PathArguments::AngleBracketed(args) = &seg.arguments {
                for arg in &args.args {
                    if let GenericArgument::Type(inner) = arg {
                        find_impl_into_path(inner, aliases, out_lines);
                    }
                }
            }
        }
    } else if let Type::Reference(ty_ref) = ty {
        find_impl_into_path(&ty_ref.elem, aliases, out_lines);
    } else if let Type::Ptr(ty_ptr) = ty {
        find_impl_into_path(&ty_ptr.elem, aliases, out_lines);
    } else if let Type::Slice(ty_slice) = ty {
        find_impl_into_path(&ty_slice.elem, aliases, out_lines);
    } else if let Type::Array(ty_array) = ty {
        find_impl_into_path(&ty_array.elem, aliases, out_lines);
    } else if let Type::Tuple(ty_tuple) = ty {
        for elem in &ty_tuple.elems {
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
        let segs: Vec<&str> = resolved.iter().map(String::as_str).collect();
        if !matches!(
            segs.as_slice(),
            ["Into"] | ["convert", "Into"] | ["std" | "core", "convert", "Into"]
        ) {
            return false;
        }
        let Some(last_seg) = trait_bound.path.segments.last() else {
            return false;
        };
        let PathArguments::AngleBracketed(args) = &last_seg.arguments else {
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

fn is_pathbuf_type(ty: &Type, aliases: &AliasStack<'_>, depth: usize) -> bool {
    if depth >= MAX_ALIAS_DEPTH {
        return false;
    }
    let Type::Path(tp) = unwrap_parens(ty) else {
        return false;
    };
    if tp.qself.is_some() {
        return false;
    }
    let resolved = aliases.resolve_path(&tp.path);
    let segs: Vec<&str> = resolved.iter().map(String::as_str).collect();
    if matches!(
        segs.as_slice(),
        ["PathBuf"] | ["path", "PathBuf"] | ["std", "path", "PathBuf"]
    ) {
        return true;
    }
    if tp.path.leading_colon.is_none()
        && tp.path.segments.len() == 1
        && let Some(seg) = tp.path.segments.first()
    {
        let name = seg.ident.unraw().to_string();
        if let Some(aliased) = aliases.lookup_type_alias(&name) {
            return is_pathbuf_type(aliased, aliases, depth + 1);
        }
    }
    false
}

fn type_mentions_any_param(ty: &Type, params: &HashSet<String>) -> bool {
    let ty = unwrap_parens(ty);
    if let Type::Path(tp) = ty {
        if tp.qself.is_none()
            && tp.path.leading_colon.is_none()
            && tp.path.segments.len() == 1
            && let Some(seg) = tp.path.segments.first()
            && params.contains(&seg.ident.unraw().to_string())
        {
            return true;
        }
        tp.path.segments.iter().any(|seg| match &seg.arguments {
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
    } else if let Type::Reference(ty_ref) = ty {
        type_mentions_any_param(&ty_ref.elem, params)
    } else if let Type::Ptr(ty_ptr) = ty {
        type_mentions_any_param(&ty_ptr.elem, params)
    } else if let Type::Slice(ty_slice) = ty {
        type_mentions_any_param(&ty_slice.elem, params)
    } else if let Type::Array(ty_array) = ty {
        type_mentions_any_param(&ty_array.elem, params)
    } else if let Type::Tuple(ty_tuple) = ty {
        ty_tuple
            .elems
            .iter()
            .any(|elem| type_mentions_any_param(elem, params))
    } else {
        false
    }
}
