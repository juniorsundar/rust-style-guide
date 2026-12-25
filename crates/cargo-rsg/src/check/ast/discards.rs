//! `ast.undocumented-discard` and `ast.no-ok-discard`: statements that throw a value away.

use proc_macro2::{LineColumn, Span, TokenStream, TokenTree};
use syn::ext::IdentExt as _;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Block, Expr, ExprAssign, ExprAwait, ExprCall, ExprMethodCall, FieldValue, Local, Macro, Pat,
    Stmt, Type,
};

use crate::check::ast::aliases::AliasStack;
use crate::check::ast::comments::SourceComments;
use crate::check::source::SourceFileEntry;
use crate::check::types::{Diagnostic, Severity};

/// The statement or `match` arm that a comment can sit above or after.
#[derive(Clone, Copy)]
pub(super) struct Extent {
    pub(super) start: LineColumn,
    pub(super) end: LineColumn,
}

impl Extent {
    pub(super) fn of(node: &impl Spanned) -> Self {
        let span = node.span();
        Self {
            start: span.start(),
            end: span.end(),
        }
    }
}

/// Check a `let` statement that binds nothing.
pub(super) fn check_local(
    entry: &SourceFileEntry,
    local: &Local,
    comments: &mut SourceComments,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(init) = &local.init else {
        return;
    };
    // With `else`, the pattern is a test on the value, so only a bare `_` discards it.
    let discards = if init.diverge.is_some() {
        is_wildcard(&local.pat)
    } else {
        binds_nothing(&local.pat)
    };
    if !discards {
        return;
    }
    let extent = Extent::of(local);
    let line = local.let_token.span.start().line;
    reject_ok(entry, &init.expr, line, diagnostics);
    if !comments.claim_above(extent.start, line) && !comments.claim_beside(extent.end) {
        report_undocumented(entry, line, diagnostics);
    }
}

/// Check `_ = ...` and wildcard-only destructuring assignments. `enclosing` is the statement
/// or `match` arm around the assignment.
pub(super) fn check_assign(
    entry: &SourceFileEntry,
    assign: &ExprAssign,
    enclosing: Extent,
    comments: &mut SourceComments,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !assignee_binds_nothing(&assign.left) {
        return;
    }
    let start = assign.left.span().start();
    reject_ok(entry, &assign.right, start.line, diagnostics);
    require_comment(entry, start, enclosing, comments, diagnostics);
}

/// Check `drop(...)`. Ending a named value early needs no comment, but dropping a value
/// computed on the spot throws it away.
pub(super) fn check_call(
    entry: &SourceFileEntry,
    call: &ExprCall,
    aliases: &AliasStack<'_>,
    enclosing: Extent,
    comments: &mut SourceComments,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(value) = dropped_value(call, aliases) else {
        return;
    };
    reject_ok(entry, value, call.span().start().line, diagnostics);
    if computes(value) {
        require_comment(entry, call.span().start(), enclosing, comments, diagnostics);
    }
}

/// Check `let _ = ...` written among a macro's arguments, such as a closure inside `vec![]`.
/// `syn` leaves those unparsed, so the statement runs from `let` to the next `;`.
pub(super) fn check_macro(
    entry: &SourceFileEntry,
    tokens: TokenStream,
    comments: &mut SourceComments,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    for (index, token) in tokens.iter().enumerate() {
        if let TokenTree::Group(group) = token {
            check_macro(entry, group.stream(), comments, diagnostics);
        }
        let rest = tokens.get(index..).unwrap_or_default();
        let Some((keyword, statement)) = wildcard_let(rest) else {
            continue;
        };
        let Some(last) = statement.last() else {
            continue;
        };
        let line = keyword.start().line;
        if ends_in_ok(statement) {
            report_ok(entry, line, diagnostics);
        }
        if !comments.claim_above(keyword.start(), line) && !comments.claim_beside(last.span().end())
        {
            report_undocumented(entry, line, diagnostics);
        }
    }
}

/// The `let` span and tokens of a `let _ ...;` statement that starts `tokens`.
fn wildcard_let(tokens: &[TokenTree]) -> Option<(Span, &[TokenTree])> {
    let [
        TokenTree::Ident(keyword),
        TokenTree::Ident(pattern),
        TokenTree::Punct(next),
        ..,
    ] = tokens
    else {
        return None;
    };
    if keyword != "let" || pattern != "_" || !matches!(next.as_char(), '=' | ':') {
        return None;
    }
    let end = tokens
        .iter()
        .position(|token| matches!(token, TokenTree::Punct(punct) if punct.as_char() == ';'))?;
    tokens
        .get(..=end)
        .map(|statement| (keyword.span(), statement))
}

/// True when a statement's tokens end in `.ok();`.
fn ends_in_ok(statement: &[TokenTree]) -> bool {
    let [
        ..,
        TokenTree::Punct(dot),
        TokenTree::Ident(name),
        TokenTree::Group(arguments),
        _,
    ] = statement
    else {
        return false;
    };
    dot.as_char() == '.' && name == "ok" && arguments.stream().is_empty()
}

/// The argument of a call to `std::mem::drop`, under whichever path the file uses.
fn dropped_value<'a>(call: &'a ExprCall, aliases: &AliasStack<'_>) -> Option<&'a Expr> {
    let mut callee = call.func.as_ref();
    while let Expr::Paren(paren) = callee {
        callee = &paren.expr;
    }
    let Expr::Path(function) = callee else {
        return None;
    };
    let resolved = aliases.resolve_path(&function.path);
    let segments: Vec<&str> = resolved.iter().map(String::as_str).collect();
    let is_drop = matches!(
        segments.as_slice(),
        ["drop"] | ["mem", "drop"] | ["std" | "core", "mem", "drop"]
    );
    if is_drop && call.args.len() == 1 {
        call.args.first()
    } else {
        None
    }
}

/// True when evaluating `value` runs a call, a macro, or an `.await`.
fn computes(value: &Expr) -> bool {
    struct Finder(bool);
    impl<'ast> Visit<'ast> for Finder {
        fn visit_expr_call(&mut self, _: &'ast ExprCall) {
            self.0 = true;
        }
        fn visit_expr_method_call(&mut self, _: &'ast ExprMethodCall) {
            self.0 = true;
        }
        fn visit_expr_await(&mut self, _: &'ast ExprAwait) {
            self.0 = true;
        }
        fn visit_macro(&mut self, node: &'ast Macro) {
            self.0 = true;
            visit::visit_macro(self, node);
        }
    }
    let mut finder = Finder(false);
    finder.visit_expr(value);
    finder.0
}

fn reject_ok(
    entry: &SourceFileEntry,
    value: &Expr,
    line: usize,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if hides_error(value) {
        report_ok(entry, line, diagnostics);
    }
}

fn report_ok(entry: &SourceFileEntry, line: usize, diagnostics: &mut Vec<Diagnostic>) {
    diagnostics.push(Diagnostic {
        rule: "ast.no-ok-discard".to_owned(),
        severity: Severity::Error,
        path: Some(entry.rel_path.clone()),
        line: Some(line),
        crate_name: Some(entry.crate_name.clone()),
        message: "`.ok()` on a discarded value hides that an error was dropped".to_owned(),
        help: Some(
            "Remove `.ok()` and handle the error, or discard the `Result` itself with a comment saying why."
                .to_owned(),
        ),
    });
}

/// True when the value being discarded was made by `.ok()`. Arguments are not searched,
/// because an `Option` passed to a function is used.
fn hides_error(value: &Expr) -> bool {
    is_ok_call(value) || value_sources(value).into_iter().any(hides_error)
}

fn is_ok_call(value: &Expr) -> bool {
    if let Expr::MethodCall(call) = value {
        call.method.unraw() == "ok" && call.args.is_empty()
    } else if let Expr::Call(call) = value
        && let Expr::Path(function) = call.func.as_ref()
    {
        let mut names = function.path.segments.iter().rev();
        names.next().is_some_and(|name| name.ident.unraw() == "ok")
            && if let Some(qualified) = &function.qself {
                // `<Result<T, E>>::ok`
                is_result_type(&qualified.ty)
            } else {
                names
                    .next()
                    .is_some_and(|name| name.ident.unraw() == "Result")
            }
    } else {
        false
    }
}

fn is_result_type(node: &Type) -> bool {
    matches!(node, Type::Path(named) if named
        .path
        .segments
        .last()
        .is_some_and(|name| name.ident.unraw() == "Result"))
}

/// The expressions whose value ends up in `value`.
fn value_sources(value: &Expr) -> Vec<&Expr> {
    if let Expr::MethodCall(node) = value {
        vec![&node.receiver]
    } else if let Expr::Paren(node) = value {
        vec![&node.expr]
    } else if let Expr::Group(node) = value {
        vec![&node.expr]
    } else if let Expr::Reference(node) = value {
        vec![&node.expr]
    } else if let Expr::Unary(node) = value {
        vec![&node.expr]
    } else if let Expr::Cast(node) = value {
        vec![&node.expr]
    } else if let Expr::Field(node) = value {
        vec![&node.base]
    } else if let Expr::Await(node) = value {
        vec![&node.base]
    } else if let Expr::Binary(node) = value {
        vec![&node.left, &node.right]
    } else if let Expr::Tuple(node) = value {
        node.elems.iter().collect()
    } else if let Expr::Array(node) = value {
        node.elems.iter().collect()
    } else if let Expr::Block(node) = value {
        tail(&node.block).into_iter().collect()
    } else if let Expr::Unsafe(node) = value {
        tail(&node.block).into_iter().collect()
    } else if let Expr::If(node) = value {
        let otherwise = node.else_branch.as_ref().map(|(_, branch)| branch.as_ref());
        tail(&node.then_branch)
            .into_iter()
            .chain(otherwise)
            .collect()
    } else if let Expr::Match(node) = value {
        node.arms.iter().map(|arm| arm.body.as_ref()).collect()
    } else {
        Vec::new()
    }
}

fn tail(block: &Block) -> Option<&Expr> {
    match block.stmts.last() {
        Some(Stmt::Expr(expr, None)) => Some(expr),
        _ => None,
    }
}

/// A comment may sit above the discard itself, or above or after what encloses it.
fn require_comment(
    entry: &SourceFileEntry,
    start: LineColumn,
    enclosing: Extent,
    comments: &mut SourceComments,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !comments.claim_above(start, start.line)
        && !comments.claim_above(enclosing.start, enclosing.start.line)
        && !comments.claim_beside(enclosing.end)
    {
        report_undocumented(entry, start.line, diagnostics);
    }
}

fn is_wildcard(pattern: &Pat) -> bool {
    if let Pat::Type(typed) = pattern {
        is_wildcard(&typed.pat)
    } else if let Pat::Paren(paren) = pattern {
        is_wildcard(&paren.pat)
    } else {
        matches!(pattern, Pat::Wild(_))
    }
}

/// True for `_` and for destructuring patterns whose every leaf is `_` or `..`.
fn binds_nothing(pattern: &Pat) -> bool {
    if let Pat::Type(typed) = pattern {
        binds_nothing(&typed.pat)
    } else if let Pat::Paren(paren) = pattern {
        binds_nothing(&paren.pat)
    } else if let Pat::Reference(reference) = pattern {
        binds_nothing(&reference.pat)
    } else if let Pat::Tuple(tuple) = pattern {
        // `let () = ...` asserts a type and throws nothing away.
        !tuple.elems.is_empty() && tuple.elems.iter().all(binds_nothing)
    } else if let Pat::Slice(slice) = pattern {
        !slice.elems.is_empty() && slice.elems.iter().all(binds_nothing)
    } else if let Pat::TupleStruct(tuple) = pattern {
        tuple.elems.iter().all(binds_nothing)
    } else if let Pat::Struct(fields) = pattern {
        fields.fields.iter().all(|field| binds_nothing(&field.pat))
    } else {
        matches!(pattern, Pat::Wild(_) | Pat::Rest(_))
    }
}

/// The expression form of [`binds_nothing`], for the left side of an assignment.
fn assignee_binds_nothing(assignee: &Expr) -> bool {
    if let Expr::Paren(paren) = assignee {
        assignee_binds_nothing(&paren.expr)
    } else if let Expr::Tuple(tuple) = assignee {
        !tuple.elems.is_empty() && tuple.elems.iter().all(assignee_binds_nothing)
    } else if let Expr::Array(array) = assignee {
        !array.elems.is_empty() && array.elems.iter().all(assignee_binds_nothing)
    } else if let Expr::Call(call) = assignee {
        call.args.iter().all(assignee_binds_nothing)
    } else if let Expr::Struct(fields) = assignee {
        fields
            .fields
            .iter()
            .all(|field: &FieldValue| assignee_binds_nothing(&field.expr))
    } else if let Expr::Range(range) = assignee {
        range.start.is_none() && range.end.is_none()
    } else {
        matches!(assignee, Expr::Infer(_))
    }
}

fn report_undocumented(entry: &SourceFileEntry, line: usize, diagnostics: &mut Vec<Diagnostic>) {
    diagnostics.push(Diagnostic {
        rule: "ast.undocumented-discard".to_owned(),
        severity: Severity::Error,
        path: Some(entry.rel_path.clone()),
        line: Some(line),
        crate_name: Some(entry.crate_name.clone()),
        message: "a value is discarded without a comment saying why".to_owned(),
        help: Some(
            "Say why in a comment above the statement or after it on the same line, or handle the value."
                .to_owned(),
        ),
    });
}
