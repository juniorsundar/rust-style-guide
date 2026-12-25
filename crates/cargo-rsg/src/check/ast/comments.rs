//! Finds the `//` comment that explains a statement, which `syn` drops.

use std::collections::HashSet;
use std::str::FromStr as _;

use proc_macro2::{LineColumn, TokenStream, TokenTree};

/// Lines of one file. Each comment documents at most one statement.
#[derive(Default)]
pub(super) struct SourceComments {
    lines: Vec<String>,
    claimed: HashSet<usize>,
}

impl SourceComments {
    pub(super) fn new(source: &str) -> Self {
        let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
        hide_string_lines(source, &mut lines);
        Self {
            lines,
            claimed: HashSet::new(),
        }
    }

    /// The text of a one-based line.
    fn line(&self, number: usize) -> &str {
        number
            .checked_sub(1)
            .and_then(|index| self.lines.get(index))
            .map_or("", String::as_str)
    }

    /// Claim the comment lines above a statement that starts at `start`. `keyword_line`
    /// differs from `start.line` when attributes precede the keyword.
    pub(super) fn claim_above(&mut self, start: LineColumn, keyword_line: usize) -> bool {
        let mut before = self.line(start.line).chars().take(start.column);
        if !before.all(char::is_whitespace) {
            return false;
        }
        let mut block = Vec::new();
        for number in (1..keyword_line).rev() {
            if is_comment(self.line(number)) {
                block.push(number);
            } else if number < start.line {
                break;
            }
        }
        self.claim(&block)
    }

    /// Claim a comment after a statement that ends at `end`, on the same line.
    pub(super) fn claim_beside(&mut self, end: LineColumn) -> bool {
        let after: String = self.line(end.line).chars().skip(end.column).collect();
        let closers =
            |next: char| next.is_whitespace() || matches!(next, ';' | ',' | ')' | '}' | ']');
        let after = after.trim_start_matches(closers);
        is_comment(after) && has_text(after) && self.claimed.insert(end.line)
    }

    fn claim(&mut self, block: &[usize]) -> bool {
        let documented = block.iter().any(|&number| has_text(self.line(number)))
            && !block.iter().any(|number| self.claimed.contains(number));
        if documented {
            self.claimed.extend(block);
        }
        documented
    }
}

/// Stop a later line of a multi-line string from reading as a comment, keeping its columns.
fn hide_string_lines(source: &str, lines: &mut [String]) {
    // `syn` has already parsed the file, so it lexes.
    let Ok(tokens) = TokenStream::from_str(source) else {
        return;
    };
    let mut pending: Vec<TokenTree> = tokens.into_iter().collect();
    while let Some(token) = pending.pop() {
        if let TokenTree::Group(group) = token {
            pending.extend(group.stream());
        } else if let TokenTree::Literal(literal) = token {
            let (start, end) = (literal.span().start().line, literal.span().end().line);
            for line in lines.iter_mut().take(end).skip(start) {
                if is_comment(line) {
                    *line = line.replacen('/', "\"", 1);
                }
            }
        }
    }
}

/// True for a `//` line that is not a doc comment. A line with `*/` may close a block
/// comment, so it does not count either.
fn is_comment(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("//")
        && !line.starts_with("///")
        && !line.starts_with("//!")
        && !line.contains("*/")
}

fn has_text(comment: &str) -> bool {
    comment.chars().any(char::is_alphanumeric)
}
