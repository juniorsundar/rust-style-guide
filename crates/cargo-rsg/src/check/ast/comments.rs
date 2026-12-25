//! Comment positions in a source file. `syn` drops comments, so they are recovered from the
//! text between tokens, which also means `//` inside a string is never taken for one.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::str::FromStr;

use proc_macro2::{LineColumn, TokenStream, TokenTree};

struct Comment {
    start: LineColumn,
    /// True when the comment holds at least one letter or digit.
    has_text: bool,
}

#[derive(Default)]
struct Line {
    /// Column of the first token character on the line.
    first_code: Option<usize>,
    /// Columns of tokens other than `;`, `,`, and closing delimiters.
    significant: Vec<usize>,
    /// Indices of the comments that cover part of this line.
    comments: Vec<usize>,
}

/// Whether a token may stand between a statement and the comment that follows it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    /// `;`, `,`, and closing delimiters.
    Closer,
    Significant,
}

/// Comments of one file, each of which documents at most one statement.
#[derive(Default)]
pub(super) struct SourceComments {
    lines: HashMap<usize, Line>,
    comments: Vec<Comment>,
    claimed: HashSet<usize>,
}

impl SourceComments {
    pub(super) fn new(source: &str) -> Self {
        let mut found = Self::default();
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        // A shebang is not Rust. Blank it so later line numbers do not move.
        let source = match source.split_once('\n') {
            Some((first, rest)) if first.starts_with("#!") && !first.starts_with("#![") => {
                format!("\n{rest}")
            }
            _ => source.to_owned(),
        };
        let Ok(tokens) = TokenStream::from_str(&source) else {
            return found;
        };
        let mut covered: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        found.record_tokens(tokens, &mut covered);
        found.record_comments(&source, &covered);
        found
    }

    fn record_tokens(
        &mut self,
        tokens: TokenStream,
        covered: &mut HashMap<usize, Vec<(usize, usize)>>,
    ) {
        let mut pending = vec![tokens];
        while let Some(stream) = pending.pop() {
            for token in stream {
                if let TokenTree::Group(group) = token {
                    let (open, close) = (group.span_open(), group.span_close());
                    let open = open.start()..open.end();
                    self.record_token(&open, TokenKind::Significant, covered);
                    let close = close.start()..close.end();
                    self.record_token(&close, TokenKind::Closer, covered);
                    pending.push(group.stream());
                } else {
                    let closes = matches!(
                        &token,
                        TokenTree::Punct(punct) if matches!(punct.as_char(), ';' | ',')
                    );
                    let kind = if closes {
                        TokenKind::Closer
                    } else {
                        TokenKind::Significant
                    };
                    let span = token.span();
                    self.record_token(&(span.start()..span.end()), kind, covered);
                }
            }
        }
    }

    fn record_token(
        &mut self,
        span: &Range<LineColumn>,
        kind: TokenKind,
        covered: &mut HashMap<usize, Vec<(usize, usize)>>,
    ) {
        let (start, end) = (span.start, span.end);
        for number in start.line..=end.line {
            let from = if number == start.line {
                start.column
            } else {
                0
            };
            let to = if number == end.line {
                end.column
            } else {
                usize::MAX
            };
            covered.entry(number).or_default().push((from, to));
            let line = self.lines.entry(number).or_default();
            line.first_code = Some(line.first_code.map_or(from, |first| first.min(from)));
            if kind == TokenKind::Significant {
                line.significant.push(from);
            }
        }
    }

    /// Everything outside tokens is whitespace or a comment.
    fn record_comments(&mut self, source: &str, covered: &HashMap<usize, Vec<(usize, usize)>>) {
        let mut scanner = Scanner::new(source);
        while let Some(at) = scanner.position() {
            let in_token = covered.get(&at.line).is_some_and(|spans| {
                spans
                    .iter()
                    .any(|&(from, to)| from <= at.column && at.column < to)
            });
            let comment = if in_token { None } else { scanner.comment() };
            let Some((has_text, last_line)) = comment else {
                scanner.advance();
                continue;
            };
            let index = self.comments.len();
            self.comments.push(Comment {
                start: at,
                has_text,
            });
            for number in at.line..=last_line {
                self.lines.entry(number).or_default().comments.push(index);
            }
        }
    }

    /// Claim the comment block on the lines above a statement that starts at `start`.
    /// `keyword_line` differs from `start.line` when attributes precede the keyword.
    pub(super) fn claim_above(&mut self, start: LineColumn, keyword_line: usize) -> bool {
        let first_on_line = self
            .lines
            .get(&start.line)
            .is_none_or(|line| line.first_code == Some(start.column));
        if !first_on_line {
            return false;
        }
        let mut block = Vec::new();
        for number in (1..keyword_line).rev() {
            let Some(line) = self.lines.get(&number) else {
                break;
            };
            if line.first_code.is_some() {
                // Attribute lines of the statement itself sit between it and its comment.
                if number >= start.line {
                    continue;
                }
                break;
            }
            block.extend_from_slice(&line.comments);
        }
        // A comment that begins after code belongs to that code.
        block.retain(|&index| {
            let began = self.comments[index].start;
            self.lines
                .get(&began.line)
                .and_then(|line| line.first_code)
                .is_none_or(|first| first > began.column)
        });
        self.claim(&block)
    }

    /// Claim a comment after a statement that ends at `end`, on the same line.
    pub(super) fn claim_beside(&mut self, end: LineColumn) -> bool {
        let Some(line) = self.lines.get(&end.line) else {
            return false;
        };
        let beside: Vec<usize> = line
            .comments
            .iter()
            .copied()
            .filter(|&index| {
                let began = self.comments[index].start;
                began.line == end.line
                    && began.column >= end.column
                    && !line
                        .significant
                        .iter()
                        .any(|&column| column >= end.column && column < began.column)
            })
            .collect();
        self.claim(&beside)
    }

    fn claim(&mut self, block: &[usize]) -> bool {
        let documented = block.iter().any(|&index| self.comments[index].has_text)
            && !block.iter().any(|index| self.claimed.contains(index));
        if documented {
            self.claimed.extend(block.iter().copied());
        }
        documented
    }
}

/// Character cursor that counts lines and columns the way token spans do.
struct Scanner {
    chars: Vec<char>,
    index: usize,
    line: usize,
    column: usize,
}

impl Scanner {
    fn new(source: &str) -> Self {
        Self {
            chars: source.chars().collect(),
            index: 0,
            line: 1,
            column: 0,
        }
    }

    fn position(&self) -> Option<LineColumn> {
        (self.index < self.chars.len()).then_some(LineColumn {
            line: self.line,
            column: self.column,
        })
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.index + ahead).copied()
    }

    fn advance(&mut self) {
        if self.peek(0) == Some('\n') {
            self.line += 1;
            self.column = 0;
        } else {
            self.column += 1;
        }
        self.index += 1;
    }

    /// Consume a comment at the cursor, returning whether it has text and its last line.
    fn comment(&mut self) -> Option<(bool, usize)> {
        let mut has_text = false;
        match (self.peek(0), self.peek(1)) {
            (Some('/'), Some('/')) => {
                while self.peek(0).is_some_and(|next| next != '\n') {
                    has_text |= self.peek(0).is_some_and(char::is_alphanumeric);
                    self.advance();
                }
                Some((has_text, self.line))
            }
            (Some('/'), Some('*')) => {
                let mut depth = 0_usize;
                while let Some(next) = self.peek(0) {
                    has_text |= next.is_alphanumeric();
                    if next == '/' && self.peek(1) == Some('*') {
                        depth += 1;
                        self.advance();
                    } else if next == '*' && self.peek(1) == Some('/') {
                        depth -= 1;
                        self.advance();
                        if depth == 0 {
                            self.advance();
                            break;
                        }
                    }
                    self.advance();
                }
                Some((has_text, self.line))
            }
            _ => None,
        }
    }
}
