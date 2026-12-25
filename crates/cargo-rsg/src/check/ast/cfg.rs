//! `cfg` / `cfg_attr` predicate analysis and attribute/identifier helpers for AST guardrails.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::ext::IdentExt as _;
use syn::meta::ParseNestedMeta;
use syn::{Attribute, ForeignItem, Ident, ImplItem, Item, Lit, Meta, Path, TraitItem};

/// Maximum nesting depth for `cfg` / `cfg_attr` recursion on untrusted source files.
const MAX_CFG_DEPTH: usize = 64;

/// Maximum backtracking states explored when checking whether a feature-only `cfg` predicate can be falsified.
const MAX_CFG_SOLVER_STEPS: usize = 65_536;

/// Whether an enclosing `cfg` / `cfg_attr` predicate already requires `cfg(test)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TestGating {
    /// Compiled in non-test builds as well.
    Production,
    /// Only compiled when `cfg(test)` is active.
    TestOnly,
}

impl TestGating {
    pub(crate) fn is_test_only(self) -> bool {
        match self {
            Self::Production => false,
            Self::TestOnly => true,
        }
    }

    fn combine(self, predicate_requires_test: bool) -> Self {
        if self.is_test_only() || predicate_requires_test {
            Self::TestOnly
        } else {
            Self::Production
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CombineOp {
    All,
    Any,
}

impl CombineOp {
    fn deciding_value(self) -> bool {
        match self {
            Self::All => false,
            Self::Any => true,
        }
    }
}

#[derive(Clone)]
pub(super) enum CfgPredicate {
    Test,
    Feature(String),
    Not(Box<Self>),
    All(Vec<Self>),
    Any(Vec<Self>),
    Other,
}

impl CfgPredicate {
    /// True when `test` appears anywhere in the predicate.
    pub(super) fn mentions_test(&self) -> bool {
        self.has_test(Nots::Even) || self.has_test(Nots::Odd)
    }

    /// True when `test` appears under an odd number of `not`s, so that turning tests on can
    /// turn the predicate off.
    pub(super) fn negates_test(&self) -> bool {
        self.has_test(Nots::Odd)
    }

    /// True when the code can be compiled into production and still be left out of tests.
    pub(super) fn swaps_out_of_tests(&self) -> bool {
        self.negates_test()
            && cfg_value(self, Build::Production) != Some(false)
            && cfg_value(self, Build::Test) != Some(true)
    }

    /// True when the predicate holds with and without `test`, whatever else is set.
    pub(super) fn always_holds(&self) -> bool {
        [Build::Production, Build::Test]
            .into_iter()
            .all(|build| cfg_value(self, build) == Some(true))
    }

    /// True when the predicate cannot hold without `test`.
    pub(super) fn requires_test(&self) -> bool {
        cfg_value_without_test(self) == Some(false)
    }

    /// True when `test` appears under a number of `not`s of the wanted parity.
    fn has_test(&self, wanted: Nots) -> bool {
        match self {
            Self::Test => wanted == Nots::Even,
            Self::Not(inner) => inner.has_test(wanted.flip()),
            Self::All(items) | Self::Any(items) => items.iter().any(|item| item.has_test(wanted)),
            Self::Feature(_) | Self::Other => false,
        }
    }
}

/// Whether a count of enclosing `not`s is even or odd.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Nots {
    Even,
    Odd,
}

impl Nots {
    fn flip(self) -> Self {
        match self {
            Self::Even => Self::Odd,
            Self::Odd => Self::Even,
        }
    }
}

/// Parse the argument of `cfg(...)` or `cfg!(...)`, which may end in a comma.
pub(super) fn parse_predicate(arguments: &TokenStream) -> CfgPredicate {
    split_at_commas(arguments.clone())
        .into_iter()
        .next()
        .map_or(CfgPredicate::Other, |predicate| {
            parse_cfg_predicate(predicate, 0)
        })
}

/// Walk nested `cfg_attr(<predicate>, ...)` token lists, invoking `visitor` for each inner attribute.
pub(crate) fn visit_cfg_attr_items(
    tokens: &TokenStream,
    gating: TestGating,
    visitor: &mut impl FnMut(TokenStream, TestGating),
) {
    visit_cfg_attr_items_with_predicates(tokens, gating, &mut |attr_tokens, test_gating, _| {
        visitor(attr_tokens, test_gating);
    });
}

pub(super) fn visit_cfg_attr_items_with_predicates(
    tokens: &TokenStream,
    gating: TestGating,
    visitor: &mut impl FnMut(TokenStream, TestGating, &[CfgPredicate]),
) {
    let mut stack = vec![(tokens.clone(), gating, Vec::new())];

    while let Some((current_tokens, current_gating, mut predicates)) = stack.pop() {
        let mut parts = split_at_commas(current_tokens).into_iter();
        let Some(predicate_tokens) = parts.next() else {
            continue;
        };
        let predicate = parse_cfg_predicate(predicate_tokens, 0);
        let test_gating = current_gating.combine(cfg_value_without_test(&predicate) == Some(false));
        predicates.push(predicate);

        let mut nested = Vec::new();
        for attr_tokens in parts {
            let mut iter = attr_tokens.clone().into_iter();
            if let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(args)), None) =
                (iter.next(), iter.next(), iter.next())
                && ident_is(&name, "cfg_attr")
            {
                nested.push((args.stream(), test_gating, predicates.clone()));
            } else {
                visitor(attr_tokens, test_gating, predicates.as_slice());
            }
        }

        // Push in reverse so nested `cfg_attr` items are visited in source order.
        for frame in nested.into_iter().rev() {
            stack.push(frame);
        }
    }
}

fn parse_cfg_predicate(predicate: TokenStream, depth: usize) -> CfgPredicate {
    if depth >= MAX_CFG_DEPTH {
        return CfgPredicate::Other;
    }
    let mut tokens = predicate.into_iter();
    let Some(TokenTree::Ident(name)) = tokens.next() else {
        return CfgPredicate::Other;
    };
    match (name.unraw().to_string().as_str(), tokens.next()) {
        ("test", None) => CfgPredicate::Test,
        ("feature", Some(TokenTree::Punct(eq))) if eq.as_char() == '=' => {
            match (tokens.next(), tokens.next()) {
                (Some(TokenTree::Literal(lit)), None) => {
                    if let Ok(Lit::Str(lit_str)) =
                        syn::parse2::<Lit>(TokenStream::from(TokenTree::Literal(lit)))
                    {
                        CfgPredicate::Feature(lit_str.value())
                    } else {
                        CfgPredicate::Other
                    }
                }
                _ => CfgPredicate::Other,
            }
        }
        ("not", Some(TokenTree::Group(args)))
            if args.delimiter() == Delimiter::Parenthesis && tokens.next().is_none() =>
        {
            let mut items = split_at_commas(args.stream()).into_iter();
            if let (Some(inner), None) = (items.next(), items.next()) {
                CfgPredicate::Not(Box::new(parse_cfg_predicate(inner, depth + 1)))
            } else {
                CfgPredicate::Other
            }
        }
        ("all", Some(TokenTree::Group(args)))
            if args.delimiter() == Delimiter::Parenthesis && tokens.next().is_none() =>
        {
            CfgPredicate::All(
                split_at_commas(args.stream())
                    .into_iter()
                    .map(|item| parse_cfg_predicate(item, depth + 1))
                    .collect(),
            )
        }
        ("any", Some(TokenTree::Group(args)))
            if args.delimiter() == Delimiter::Parenthesis && tokens.next().is_none() =>
        {
            CfgPredicate::Any(
                split_at_commas(args.stream())
                    .into_iter()
                    .map(|item| parse_cfg_predicate(item, depth + 1))
                    .collect(),
            )
        }
        _ => CfgPredicate::Other,
    }
}

/// Whether `test` is set.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Build {
    Production,
    Test,
}

/// Evaluate a `cfg` predicate with `test` disabled; `None` means it depends on other configuration.
fn cfg_value_without_test(predicate: &CfgPredicate) -> Option<bool> {
    cfg_value(predicate, Build::Production)
}

fn cfg_value(predicate: &CfgPredicate, build: Build) -> Option<bool> {
    match predicate {
        CfgPredicate::Test => Some(build == Build::Test),
        CfgPredicate::Feature(_) | CfgPredicate::Other => None,
        CfgPredicate::Not(inner) => cfg_value(inner, build).map(|value| !value),
        CfgPredicate::All(items) => combine_cfg_values(items, CombineOp::All, build),
        CfgPredicate::Any(items) => combine_cfg_values(items, CombineOp::Any, build),
    }
}

/// Combine `all(...)` or `any(...)` arguments.
fn combine_cfg_values(items: &[CfgPredicate], op: CombineOp, build: Build) -> Option<bool> {
    let deciding = op.deciding_value();
    let values: Vec<Option<bool>> = items.iter().map(|item| cfg_value(item, build)).collect();
    if values.contains(&Some(deciding)) {
        Some(deciding)
    } else if values.contains(&None) {
        None
    } else {
        Some(!deciding)
    }
}

/// Return true when enclosing `cfg_attr` predicates depend only on Cargo features (with `test` = true)
/// and some choice of features makes their conjunction false.
pub(super) fn predicates_allow_conditional_ignore(predicates: &[CfgPredicate]) -> bool {
    let mut features = Vec::new();
    if !predicates
        .iter()
        .all(|predicate| collect_feature_only_names(predicate, &mut features))
    {
        return false;
    }

    // Backtracking depth is bounded by `MAX_CFG_DEPTH` and total states by `MAX_CFG_SOLVER_STEPS`
    // so adversarial predicates cannot cause stack overflow or exponential runtime; anything that
    // exhausts the budget is conservatively rejected and requires `allow-ignored-tests`.
    if features.len() > MAX_CFG_DEPTH {
        return false;
    }

    let mut solver = CfgFalsifier {
        predicates,
        features: &features,
        assignments: vec![None; features.len()],
        steps_remaining: MAX_CFG_SOLVER_STEPS,
    };
    solver.can_falsify(0)
}

struct CfgFalsifier<'a> {
    predicates: &'a [CfgPredicate],
    features: &'a [String],
    assignments: Vec<Option<bool>>,
    steps_remaining: usize,
}

impl CfgFalsifier<'_> {
    fn can_falsify(&mut self, next_index: usize) -> bool {
        if self.steps_remaining == 0 {
            return false;
        }
        self.steps_remaining -= 1;

        let mut all_known_true = true;
        for predicate in self.predicates {
            match evaluate_in_test_build(predicate, self.features, &self.assignments) {
                Some(false) => return true,
                Some(true) => {}
                None => all_known_true = false,
            }
        }
        if all_known_true || next_index >= self.features.len() {
            return false;
        }

        for value in [false, true] {
            if let Some(slot) = self.assignments.get_mut(next_index) {
                *slot = Some(value);
            }
            if self.can_falsify(next_index + 1) {
                return true;
            }
        }
        if let Some(slot) = self.assignments.get_mut(next_index) {
            *slot = None;
        }
        false
    }
}

fn collect_feature_only_names(predicate: &CfgPredicate, features: &mut Vec<String>) -> bool {
    match predicate {
        CfgPredicate::Test => true,
        CfgPredicate::Feature(name) => {
            if !features.contains(name) {
                features.push(name.clone());
            }
            true
        }
        CfgPredicate::Not(inner) => collect_feature_only_names(inner, features),
        CfgPredicate::All(items) | CfgPredicate::Any(items) => items
            .iter()
            .all(|item| collect_feature_only_names(item, features)),
        CfgPredicate::Other => false,
    }
}

fn evaluate_in_test_build(
    predicate: &CfgPredicate,
    features: &[String],
    assignments: &[Option<bool>],
) -> Option<bool> {
    match predicate {
        CfgPredicate::Test | CfgPredicate::Other => Some(true),
        CfgPredicate::Feature(name) => features
            .iter()
            .position(|feature| feature == name)
            .and_then(|idx| assignments.get(idx).copied().flatten()),
        CfgPredicate::Not(inner) => {
            evaluate_in_test_build(inner, features, assignments).map(|value| !value)
        }
        CfgPredicate::All(items) => {
            let mut unknown = false;
            for item in items {
                match evaluate_in_test_build(item, features, assignments) {
                    Some(false) => return Some(false),
                    Some(true) => {}
                    None => unknown = true,
                }
            }
            (!unknown).then_some(true)
        }
        CfgPredicate::Any(items) => {
            let mut unknown = false;
            for item in items {
                match evaluate_in_test_build(item, features, assignments) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => unknown = true,
                }
            }
            (!unknown).then_some(false)
        }
    }
}

fn split_at_commas(tokens: TokenStream) -> Vec<TokenStream> {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    tokens
        .split(|token| matches!(token, TokenTree::Punct(punct) if punct.as_char() == ','))
        .filter(|part| !part.is_empty())
        .map(|part| part.iter().cloned().collect())
        .collect()
}

/// Return true when the leading `cfg`/`cfg_attr` predicate can never hold without `test`.
fn predicate_requires_test(args: &TokenStream) -> bool {
    split_at_commas(args.clone())
        .into_iter()
        .next()
        .is_some_and(|predicate| {
            cfg_value_without_test(&parse_cfg_predicate(predicate, 0)) == Some(false)
        })
}

pub(crate) fn attrs_have_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        path_is_ident(attr.path(), "cfg")
            && matches!(&attr.meta, Meta::List(list) if predicate_requires_test(&list.tokens))
    })
}

pub(super) fn attrs_have_feature_gate(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !path_is_ident(attr.path(), "cfg") {
            return false;
        }
        let mut found = false;
        if attr
            .parse_nested_meta(|meta| {
                if meta_has_feature(&meta) {
                    found = true;
                }
                Ok(())
            })
            .is_ok()
        {
            return found;
        }
        found
    })
}

fn meta_has_feature(meta: &ParseNestedMeta<'_>) -> bool {
    if path_is_ident(&meta.path, "feature") {
        if let Ok(value) = meta.value()
            && value.parse::<Lit>().is_ok()
        {
            return true;
        }
        return true;
    }
    let mut found = false;
    if meta
        .parse_nested_meta(|nested| {
            if meta_has_feature(&nested) {
                found = true;
            }
            Ok(())
        })
        .is_ok()
    {
        return found;
    }
    found
}

pub(super) fn attrs_have_test_attr(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path()
            .segments
            .last()
            .is_some_and(|seg| ident_is(&seg.ident, "test"))
    })
}

pub(super) fn ident_is(ident: &Ident, expected: &str) -> bool {
    ident.unraw() == expected
}

pub(crate) fn path_is_ident(path: &Path, expected: &str) -> bool {
    path.get_ident()
        .is_some_and(|ident| ident_is(ident, expected))
}

pub(super) fn path_to_string(path: &Path) -> String {
    path.segments
        .iter()
        .map(|seg| seg.ident.unraw().to_string())
        .collect::<Vec<_>>()
        .join("::")
}

pub(super) fn item_attrs(item: &Item) -> Option<&[Attribute]> {
    match item {
        Item::Const(node) => Some(&node.attrs),
        Item::Enum(node) => Some(&node.attrs),
        Item::ExternCrate(node) => Some(&node.attrs),
        Item::Fn(node) => Some(&node.attrs),
        Item::ForeignMod(node) => Some(&node.attrs),
        Item::Impl(node) => Some(&node.attrs),
        Item::Macro(node) => Some(&node.attrs),
        Item::Mod(node) => Some(&node.attrs),
        Item::Static(node) => Some(&node.attrs),
        Item::Struct(node) => Some(&node.attrs),
        Item::Trait(node) => Some(&node.attrs),
        Item::TraitAlias(node) => Some(&node.attrs),
        Item::Type(node) => Some(&node.attrs),
        Item::Union(node) => Some(&node.attrs),
        Item::Use(node) => Some(&node.attrs),
        Item::Verbatim(_) | _ => None,
    }
}

pub(super) fn foreign_item_attrs(item: &ForeignItem) -> Option<&[Attribute]> {
    match item {
        ForeignItem::Fn(node) => Some(node.attrs.as_slice()),
        ForeignItem::Static(node) => Some(node.attrs.as_slice()),
        ForeignItem::Type(node) => Some(node.attrs.as_slice()),
        ForeignItem::Macro(node) => Some(node.attrs.as_slice()),
        ForeignItem::Verbatim(_) | _ => None,
    }
}

pub(super) fn impl_item_attrs(item: &ImplItem) -> Option<&[Attribute]> {
    match item {
        ImplItem::Const(node) => Some(node.attrs.as_slice()),
        ImplItem::Fn(node) => Some(node.attrs.as_slice()),
        ImplItem::Type(node) => Some(node.attrs.as_slice()),
        ImplItem::Macro(node) => Some(node.attrs.as_slice()),
        ImplItem::Verbatim(_) | _ => None,
    }
}

pub(super) fn trait_item_attrs(item: &TraitItem) -> Option<&[Attribute]> {
    match item {
        TraitItem::Const(node) => Some(node.attrs.as_slice()),
        TraitItem::Fn(node) => Some(node.attrs.as_slice()),
        TraitItem::Type(node) => Some(node.attrs.as_slice()),
        TraitItem::Macro(node) => Some(node.attrs.as_slice()),
        TraitItem::Verbatim(_) | _ => None,
    }
}
