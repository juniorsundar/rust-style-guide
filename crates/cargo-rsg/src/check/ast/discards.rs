//! `ast.undocumented-discard` and `ast.no-ok-discard`: statements that throw a value away.

use proc_macro2::LineColumn;
use syn::ext::IdentExt as _;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Expr, ExprAssign, ExprCall, ExprInfer, ExprMethodCall, ExprPath, Local, PatIdent, PatRest,
    PatWild, Type,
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
    let mut bindings = Bindings::default();
    bindings.visit_pat(&local.pat);
    // With `else`, the pattern tests the value instead of discarding it.
    if init.diverge.is_some() || !bindings.discard_everything() {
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
    let mut bindings = Bindings::default();
    bindings.visit_expr(&assign.left);
    if !bindings.discard_everything() {
        return;
    }
    let start = assign.left.span().start();
    reject_ok(entry, &assign.right, start.line, diagnostics);
    require_comment(entry, start, enclosing, comments, diagnostics);
}

/// Check `drop(...)`. Dropping anything but a variable, a field, or a tuple of those needs a
/// comment.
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
    if !is_place(value) {
        require_comment(entry, call.span().start(), enclosing, comments, diagnostics);
    }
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

/// True for a variable or field, or a tuple of them: dropping it only ends a value early.
fn is_place(value: &Expr) -> bool {
    if let Expr::Field(field) = value {
        is_place(&field.base)
    } else if let Expr::Tuple(tuple) = value {
        tuple.elems.iter().all(is_place)
    } else {
        matches!(value, Expr::Path(_))
    }
}

fn reject_ok(
    entry: &SourceFileEntry,
    value: &Expr,
    line: usize,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !hides_error(value) {
        return;
    }
    diagnostics.push(Diagnostic {
        rule: "ast.no-ok-discard".to_owned(),
        severity: Severity::Error,
        path: Some(entry.rel_path.clone()),
        line: Some(line),
        crate_name: Some(entry.crate_name.clone()),
        message: "`.ok()` in a discarded value hides that an error was dropped".to_owned(),
        help: Some(
            "Remove `.ok()` and handle the error, or discard the `Result` itself with a comment saying why."
                .to_owned(),
        ),
    });
}

/// True when `.ok()`, or a path ending in `::ok` such as `Result::ok`, appears anywhere in the
/// discarded value.
fn hides_error(value: &Expr) -> bool {
    struct Finder(bool);
    impl<'ast> Visit<'ast> for Finder {
        fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
            self.0 |= call.method.unraw() == "ok" && call.args.is_empty();
            visit::visit_expr_method_call(self, call);
        }
        fn visit_expr_path(&mut self, function: &'ast ExprPath) {
            let segments = &function.path.segments;
            // `<Result<T, E>>::ok` has one segment and a `qself`.
            self.0 |= (function.qself.is_some() || segments.len() > 1)
                && segments
                    .last()
                    .is_some_and(|name| name.ident.unraw() == "ok");
        }
    }
    let mut finder = Finder(false);
    finder.visit_expr(value);
    finder.0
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

/// Looks for names, `_` and `..` in a pattern, or in the left side of an assignment.
#[derive(Default)]
struct Bindings {
    named: bool,
    wildcard: bool,
}

impl Bindings {
    fn discard_everything(&self) -> bool {
        self.wildcard && !self.named
    }
}

impl<'ast> Visit<'ast> for Bindings {
    fn visit_pat_ident(&mut self, _: &'ast PatIdent) {
        self.named = true;
    }
    fn visit_expr_path(&mut self, _: &'ast ExprPath) {
        self.named = true;
    }
    // In `Wrapper(_) = ...` the callee names a type, not a binding.
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        for argument in &call.args {
            self.visit_expr(argument);
        }
    }
    fn visit_pat_rest(&mut self, _: &'ast PatRest) {
        self.wildcard = true;
    }
    fn visit_pat_wild(&mut self, _: &'ast PatWild) {
        self.wildcard = true;
    }
    fn visit_expr_infer(&mut self, _: &'ast ExprInfer) {
        self.wildcard = true;
    }
    fn visit_type(&mut self, _: &'ast Type) {}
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
