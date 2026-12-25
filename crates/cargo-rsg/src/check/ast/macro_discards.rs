//! The discard rules for code written among a macro's arguments, such as a closure inside
//! `vec![]`, which `syn` leaves unparsed.

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::parse::Parser as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Arm, Block, Expr, ExprAssign, ExprCall, Item, Local, Macro, Stmt, Token};

use crate::check::ast::aliases::AliasStack;
use crate::check::ast::cfg::{attrs_have_cfg_test, attrs_have_test_attr, item_attrs};
use crate::check::ast::comments::SourceComments;
use crate::check::ast::discards::{
    Extent, check_assign, check_call, check_local, report_ok, report_undocumented,
};
use crate::check::source::SourceFileEntry;
use crate::check::types::Diagnostic;

/// Deepest group nesting inside a macro that is still parsed and searched.
const MAX_MACRO_NESTING: usize = 64;

/// The tokens of a macro call that can end up running. `stringify!` only quotes its argument,
/// and the matchers of `macro_rules!` are patterns.
pub(super) fn executed_tokens(node: &Macro) -> TokenStream {
    let name = node.path.segments.last().map(|segment| &segment.ident);
    if name.is_some_and(|name| name == "stringify") {
        TokenStream::new()
    } else if name.is_some_and(|name| name == "macro_rules") {
        transcribers(&node.tokens)
    } else {
        node.tokens.clone()
    }
}

/// The group after each `=>` of a `macro_rules!` body.
fn transcribers(body: &TokenStream) -> TokenStream {
    let tokens: Vec<TokenTree> = body.clone().into_iter().collect();
    tokens
        .windows(3)
        .filter_map(|window| match window {
            [
                TokenTree::Punct(equals),
                TokenTree::Punct(arrow),
                group @ TokenTree::Group(_),
            ] if equals.as_char() == '=' && arrow.as_char() == '>' => Some(group.clone()),
            _ => None,
        })
        .collect()
}

/// Check the discards among a macro's arguments.
pub(super) fn check_macro(
    entry: &SourceFileEntry,
    tokens: TokenStream,
    aliases: &AliasStack<'_>,
    comments: &mut SourceComments,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if nests_deeper_than(&tokens, MAX_MACRO_NESTING) {
        return;
    }
    InMacro {
        entry,
        aliases,
        comments,
        diagnostics,
        enclosing: Vec::new(),
    }
    .search(tokens);
}

fn nests_deeper_than(tokens: &TokenStream, limit: usize) -> bool {
    let mut pending = vec![(tokens.clone(), 0)];
    while let Some((stream, depth)) = pending.pop() {
        for token in stream {
            if let TokenTree::Group(group) = token {
                if depth >= limit {
                    return true;
                }
                pending.push((group.stream(), depth + 1));
            }
        }
    }
    false
}

/// Runs the discard checks on code parsed out of a macro. `AstVisitor` cannot do it, because
/// it borrows from the file's syntax tree and this code is parsed afterwards.
struct InMacro<'a, 'ast> {
    entry: &'a SourceFileEntry,
    aliases: &'a AliasStack<'ast>,
    comments: &'a mut SourceComments,
    diagnostics: &'a mut Vec<Diagnostic>,
    enclosing: Vec<Extent>,
}

impl InMacro<'_, '_> {
    /// Read `tokens` as expressions or statements where they are Rust, and token by token
    /// where they are not, as in a `macro_rules!` template.
    fn search(&mut self, tokens: TokenStream) {
        if let Ok(list) = Punctuated::<Expr, Token![,]>::parse_terminated.parse2(tokens.clone()) {
            for expr in &list {
                self.visit_expr(expr);
            }
        } else if let Ok(statements) = Block::parse_within.parse2(tokens.clone()) {
            for statement in &statements {
                self.visit_stmt(statement);
            }
        } else {
            let tokens: Vec<TokenTree> = tokens.into_iter().collect();
            for (index, token) in tokens.iter().enumerate() {
                if let TokenTree::Group(group) = token {
                    self.search(group.stream());
                }
                self.check_tokens(tokens.get(index..).unwrap_or_default());
            }
        }
    }

    /// Check a `let _` statement that starts `tokens` and runs to the next `;`.
    fn check_tokens(&mut self, tokens: &[TokenTree]) {
        let Some((keyword, statement)) = wildcard_let(tokens) else {
            return;
        };
        let Some(last) = statement.last() else {
            return;
        };
        let line = keyword.start().line;
        if ends_in_ok(statement) {
            report_ok(self.entry, line, self.diagnostics);
        }
        if !self.comments.claim_above(keyword.start(), line)
            && !self.comments.claim_beside(last.span().end())
        {
            report_undocumented(self.entry, line, self.diagnostics);
        }
    }

    fn extent(&self, node: &impl Spanned) -> Extent {
        self.enclosing
            .last()
            .copied()
            .unwrap_or_else(|| Extent::of(node))
    }
}

impl<'ast> Visit<'ast> for InMacro<'_, '_> {
    fn visit_stmt(&mut self, statement: &'ast Stmt) {
        self.enclosing.push(Extent::of(statement));
        visit::visit_stmt(self, statement);
        self.enclosing.pop();
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        if !attrs_have_cfg_test(&arm.attrs) {
            self.enclosing.push(Extent::of(arm));
            visit::visit_arm(self, arm);
            self.enclosing.pop();
        }
    }

    fn visit_item(&mut self, item: &'ast Item) {
        let test_only = item_attrs(item)
            .is_some_and(|attrs| attrs_have_cfg_test(attrs) || attrs_have_test_attr(attrs));
        if !test_only {
            visit::visit_item(self, item);
        }
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if !attrs_have_cfg_test(&local.attrs) {
            check_local(self.entry, local, self.comments, self.diagnostics);
            visit::visit_local(self, local);
        }
    }

    fn visit_expr_assign(&mut self, assign: &'ast ExprAssign) {
        let enclosing = self.extent(assign);
        check_assign(
            self.entry,
            assign,
            enclosing,
            self.comments,
            self.diagnostics,
        );
        visit::visit_expr_assign(self, assign);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let enclosing = self.extent(call);
        check_call(
            self.entry,
            call,
            self.aliases,
            enclosing,
            self.comments,
            self.diagnostics,
        );
        visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        self.search(executed_tokens(node));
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
