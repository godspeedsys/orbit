//! Work package: foundation. Implements the lexical rules of 9.1. Delivered first, to the Text track (15.2).
//!
//! The lexer never fails: what it cannot read becomes a [`Tok::Bad`] token and a [`Problem`], and what it can guess
//! (`6 in`, `12 inches`, `# a comment`) becomes the token that was meant and a problem that carries the correction, so
//! that one mistake gives one diagnostic.

use crate::diag::codes;
use crate::ids::{RecordId, Sym};
use crate::lang::expr::parse::relation;
use crate::units::{parse_length, LenLit};

/// A byte range of the text that was lexed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ByteSpan {
    pub start: u32,
    pub end: u32,
}

impl ByteSpan {
    pub fn new(start: usize, end: usize) -> ByteSpan {
        let clip = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        ByteSpan {
            start: clip(start),
            end: clip(end),
        }
    }

    /// The text the span covers; empty when the span is not one of `text`.
    pub fn of<'t>(&self, text: &'t str) -> &'t str {
        text.get(self.start as usize..self.end as usize)
            .unwrap_or("")
    }

    pub fn contains(&self, other: ByteSpan) -> bool {
        self.start <= other.start && other.end <= self.end
    }

    /// The smallest span that covers both.
    pub fn to(&self, other: ByteSpan) -> ByteSpan {
        ByteSpan {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

/// Punctuation and operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum P {
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Dot,
    DotDot,
    Plus,
    Minus,
    Star,
    Slash,
    Amp,
    Pipe,
    Assign,
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
}

/// The tokens of 9.1. Every word is an `Ident`, the reserved ones too: which words are reserved depends on where they
/// stand (9.2).
#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(Sym),
    /// `@` and 26 characters
    Id(RecordId),
    Int(i64),
    Number(f64),
    Len(LenLit),
    /// radians
    Angle(f64),
    /// 55% is 0.55
    Percent(f64),
    Ratio(f64, f64),
    Color([u8; 4]),
    /// a string with its escapes resolved
    Str(String),
    Punct(P),
    /// Text that is no token; its problem has been reported.
    Bad,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub span: ByteSpan,
    /// The first token of its line.
    pub first: bool,
    /// How many blank lines stand directly above it, between it and the token or comment before it.
    pub blank: u32,
    /// Bytes between the start of the line and the first token of the line.
    pub indent: u32,
}

/// One `//` comment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    /// What follows the `//`, without the white space at the end of the line.
    pub text: Sym,
    pub span: ByteSpan,
    /// Nothing but white space stands before it on its line.
    pub own_line: bool,
    /// How many blank lines stand directly above it.
    pub blank: u32,
}

/// A mistake in the text, before it is known which record it lies in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub code: &'static str,
    pub span: ByteSpan,
    pub message: String,
    /// The correction: what to replace, and by what.
    pub edit: Option<(ByteSpan, String)>,
    /// The tokens after it cannot be trusted: a parse error in the same field or statement is a consequence and is not
    /// reported again.
    pub hard: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    /// Each comment with the index of the token that follows it.
    pub comments: Vec<(u32, Comment)>,
    pub problems: Vec<Problem>,
}

/// Reads the text of a file into tokens. Section 9.1.
pub fn lex(text: &str) -> Lexed {
    read(text, false)
}

/// Reads the text of one value. No statement begins in it, so `#8B2E1E` is a colour wherever it stands, and a `/` at the
/// start of a line divides.
pub fn lex_value(text: &str) -> Lexed {
    read(text, true)
}

fn read(text: &str, value: bool) -> Lexed {
    let mut lexer = Lexer {
        text,
        bytes: text.as_bytes(),
        value,
        out: Lexed::default(),
        at: 0,
        lines: 0,
        line_start: 0,
        fresh: true,
        indent: 0,
        depth: 0,
        lists: 0,
    };
    lexer.run();
    lexer.out.problems.sort_by_key(|p| p.span);
    lexer.out
}

/// The units of a length and an angle, by their spelling in letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    M,
    Cm,
    Mm,
    Ft,
    In,
    FtMark,
    InMark,
    Deg,
}

impl Unit {
    fn word(text: &str) -> Option<Unit> {
        Some(match text {
            "m" => Unit::M,
            "cm" => Unit::Cm,
            "mm" => Unit::Mm,
            "ft" => Unit::Ft,
            "in" => Unit::In,
            "deg" => Unit::Deg,
            _ => return None,
        })
    }

    /// A unit written out, as `12 feet` is.
    fn long_word(text: &str) -> Option<Unit> {
        Some(match text.to_ascii_lowercase().as_str() {
            "metre" | "metres" | "meter" | "meters" => Unit::M,
            "centimetre" | "centimetres" | "centimeter" | "centimeters" => Unit::Cm,
            "millimetre" | "millimetres" | "millimeter" | "millimeters" => Unit::Mm,
            "foot" | "feet" => Unit::Ft,
            "inch" | "inches" => Unit::In,
            "degree" | "degrees" => Unit::Deg,
            _ => return None,
        })
    }

    fn text(self) -> &'static str {
        match self {
            Unit::M => "m",
            Unit::Cm => "cm",
            Unit::Mm => "mm",
            Unit::Ft => "ft",
            Unit::In => "in",
            Unit::FtMark => "'",
            Unit::InMark => "\"",
            Unit::Deg => "deg",
        }
    }

    fn is_feet(self) -> bool {
        matches!(self, Unit::Ft | Unit::FtMark)
    }

    fn is_inches(self) -> bool {
        matches!(self, Unit::In | Unit::InMark)
    }

    fn is_mark(self) -> bool {
        matches!(self, Unit::FtMark | Unit::InMark)
    }
}

/// The three ways to write the number of a length.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// `6 1/2`
    Mixed,
    /// `1/2`
    Fraction,
    /// `6` or `6.5`
    Plain,
}

/// A number and its unit: one half of `12'-6 1/2"`, or the whole of `3.5m`.
struct Part {
    form: Form,
    /// Where the number ends and where the unit ends.
    number_end: usize,
    end: usize,
    unit: Unit,
    /// The unit is separated from the number by white space.
    spaced: bool,
    whole: bool,
}

struct Lexer<'t> {
    text: &'t str,
    bytes: &'t [u8],
    out: Lexed,
    at: usize,
    /// The text is one value.
    value: bool,
    /// Line ends since the last token or comment.
    lines: u32,
    line_start: usize,
    /// No token or comment has been read on this line.
    fresh: bool,
    indent: usize,
    /// Open parentheses and brackets.
    depth: u32,
    /// Open `<` of the type `List<T>`: a `>` that closes one is never the start of `>=`.
    lists: u32,
}

impl<'t> Lexer<'t> {
    fn byte(&self, i: usize) -> u8 {
        self.bytes.get(i).copied().unwrap_or(0)
    }

    fn slice(&self, from: usize, to: usize) -> &'t str {
        self.text.get(from..to).unwrap_or("")
    }

    /// The end of the run of letters, digits and underscores that starts at `i`.
    fn word_end(&self, mut i: usize) -> usize {
        while self.byte(i).is_ascii_alphanumeric() || self.byte(i) == b'_' {
            i += 1;
        }
        i
    }

    fn digits_end(&self, mut i: usize) -> usize {
        while self.byte(i).is_ascii_digit() {
            i += 1;
        }
        i
    }

    fn blanks_end(&self, mut i: usize) -> usize {
        while matches!(self.byte(i), b' ' | b'\t') {
            i += 1;
        }
        i
    }

    fn line_end(&self, i: usize) -> usize {
        let rest = self.bytes.get(i..).unwrap_or(&[]);
        rest.iter()
            .position(|b| *b == b'\n')
            .map_or(self.bytes.len(), |n| i + n)
    }

    fn problem(&mut self, code: &'static str, from: usize, to: usize, message: String) {
        self.out.problems.push(Problem {
            code,
            span: ByteSpan::new(from, to),
            message,
            edit: None,
            hard: true,
        });
    }

    /// A problem whose correction is known: the lexer goes on as if the text had been written so.
    fn corrected(
        &mut self,
        code: &'static str,
        from: usize,
        to: usize,
        message: String,
        text: String,
    ) {
        self.out.problems.push(Problem {
            code,
            span: ByteSpan::new(from, to),
            message,
            edit: Some((ByteSpan::new(from, to), text)),
            hard: false,
        });
    }

    /// Ends the token that starts at `from` and goes on at `to`.
    fn push(&mut self, tok: Tok, from: usize, to: usize) {
        let first = self.fresh || self.out.tokens.is_empty();
        if self.fresh {
            self.indent = from.saturating_sub(self.line_start);
        }
        self.out.tokens.push(Token {
            tok,
            span: ByteSpan::new(from, to),
            first,
            blank: self.blank(),
            indent: u32::try_from(self.indent).unwrap_or(u32::MAX),
        });
        self.fresh = false;
        self.lines = 0;
        self.at = to;
    }

    fn blank(&self) -> u32 {
        // The first line of the text has no line end before it.
        let started = !self.out.tokens.is_empty() || !self.out.comments.is_empty();
        self.lines.saturating_sub(u32::from(started))
    }

    /// Records the comment `text` that stands at `from..to`.
    fn comment(&mut self, text: &str, from: usize, to: usize) {
        let own_line = self.fresh;
        let next = u32::try_from(self.out.tokens.len()).unwrap_or(u32::MAX);
        let comment = Comment {
            text: text.trim_end().into(),
            span: ByteSpan::new(from, from.max(to)),
            own_line,
            blank: self.blank(),
        };
        self.out.comments.push((next, comment));
        self.lines = 0;
        self.at = to;
    }

    fn newline(&mut self) {
        self.at += 1;
        self.lines += 1;
        self.line_start = self.at;
        self.fresh = true;
        self.lists = 0;
    }

    fn run(&mut self) {
        if self.text.starts_with('\u{feff}') {
            self.at = 3;
            self.line_start = 3;
        }
        while self.at < self.bytes.len() {
            let i = self.at;
            let c = self.byte(i);
            match c {
                b'\n' => self.newline(),
                b' ' | b'\t' | b'\r' => self.at += 1,
                b'/' if self.byte(i + 1) == b'/' => {
                    let end = self.line_end(i);
                    let text = self.slice(i + 2, end);
                    let used = i + 2 + text.trim_end().len();
                    self.comment(text, i, used);
                }
                b'/' if self.byte(i + 1) == b'*' => self.block_comment(),
                b'/' if self.fresh && self.depth == 0 && !self.value => {
                    let message = "a comment starts with `//`, and an expression goes on over a line end only inside \
                                   parentheses or brackets";
                    self.corrected(codes::E_COMMENT, i, i + 1, message.into(), "//".into());
                    let end = self.line_end(i);
                    let text = self.slice(i + 1, end);
                    self.comment(text, i, i + 1 + text.trim_end().len());
                }
                b'0'..=b'9' => self.number(),
                b'.' if self.byte(i + 1).is_ascii_digit() && !self.after_value() => {
                    self.bare_fraction()
                }
                b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                    let end = self.word_end(i);
                    self.push(Tok::Ident(self.slice(i, end).into()), i, end);
                }
                b'"' | b'\'' => self.string(c),
                b'@' => {
                    let end = self.word_end(i + 1);
                    match RecordId::parse_spelled(self.slice(i, end)) {
                        Some(id) => self.push(Tok::Id(id), i, end),
                        None => {
                            let message = "a record id is `@` and exactly 26 characters of lower-case Crockford base 32 \
                                           (`0` to `9`, `a` to `z` without `i`, `l`, `o` and `u`), the first `0` to `7`";
                            self.problem(codes::E_PARSE, i, end, message.into());
                            self.push(Tok::Bad, i, end);
                        }
                    }
                }
                b'#' => self.hash(),
                b';' => {
                    let message =
                        "a statement or a field ends at the end of its line, not at a `;`";
                    self.corrected(codes::E_PARSE, i, i + 1, message.into(), "\n".into());
                    self.at += 1;
                    self.fresh = true;
                }
                _ => self.punct(c),
            }
        }
    }

    /// The last token on this line is the end of a value, so a `.` after it is a member access.
    fn after_value(&self) -> bool {
        !self.fresh
            && matches!(
                self.out.tokens.last().map(|t| &t.tok),
                Some(
                    Tok::Ident(_)
                        | Tok::Id(_)
                        | Tok::Punct(P::RParen | P::RBracket | P::RBrace | P::Dot)
                )
            )
    }

    fn punct(&mut self, c: u8) {
        let i = self.at;
        let next = self.byte(i + 1);
        let (p, len) = match (c, next) {
            (b'(', _) => (P::LParen, 1),
            (b')', _) => (P::RParen, 1),
            (b'[', _) => (P::LBracket, 1),
            (b']', _) => (P::RBracket, 1),
            (b'{', _) => (P::LBrace, 1),
            (b'}', _) => (P::RBrace, 1),
            (b',', _) => (P::Comma, 1),
            (b':', _) => (P::Colon, 1),
            (b'.', b'.') => (P::DotDot, 2),
            (b'.', _) => (P::Dot, 1),
            (b'+', _) => (P::Plus, 1),
            (b'-', _) => (P::Minus, 1),
            (b'*', _) => (P::Star, 1),
            (b'/', _) => (P::Slash, 1),
            (b'=', b'=') => (P::EqEq, 2),
            (b'=', _) => (P::Assign, 1),
            (b'!', b'=') => (P::NotEq, 2),
            (b'<', b'=') => (P::Le, 2),
            (b'<', _) => {
                let list = matches!(self.out.tokens.last().map(|t| &t.tok), Some(Tok::Ident(w)) if &**w == "List");
                self.lists += u32::from(list);
                (P::Lt, 1)
            }
            (b'>', _) if self.lists > 0 => {
                self.lists -= 1;
                (P::Gt, 1)
            }
            (b'>', b'=') => (P::Ge, 2),
            (b'>', _) => (P::Gt, 1),
            (b'&', b'&') => return self.word_operator("&&", "and"),
            (b'|', b'|') => return self.word_operator("||", "or"),
            (b'!', _) => return self.word_operator("!", "not"),
            (b'&', _) => (P::Amp, 1),
            (b'|', _) => (P::Pipe, 1),
            _ => return self.unexpected(),
        };
        match p {
            P::LParen | P::LBracket => self.depth += 1,
            P::RParen | P::RBracket => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
        self.push(Tok::Punct(p), i, i + len);
    }

    fn word_operator(&mut self, written: &str, word: &str) {
        let (i, end) = (self.at, self.at + written.len());
        let message = format!("the operator is written `{word}`, not `{written}`");
        let spaced = match written {
            "!" => format!("{word} "),
            _ => format!(" {word} "),
        };
        self.corrected(codes::E_PARSE, i, end, message, spaced);
        self.push(Tok::Ident(word.into()), i, end);
    }

    fn unexpected(&mut self) {
        let i = self.at;
        let c = self
            .text
            .get(i..)
            .and_then(|t| t.chars().next())
            .unwrap_or(' ');
        let end = i + c.len_utf8();
        if matches!(c, '\u{2018}' | '\u{201c}') && self.curly(i, end) {
            return;
        }
        let message = match c {
            '%' => "there is no `%` operator: `%` is only the percent mark, directly after a number; use `mod(a, b)`"
                .into(),
            '\u{2018}' | '\u{2019}' | '\u{201c}' | '\u{201d}' | '\u{2032}' | '\u{2033}' => {
                format!("`{c}` is not a quote mark of the language; write `'` for feet, `\"` for inches and strings")
            }
            _ => format!("`{}` has no meaning here", c.escape_debug()),
        };
        self.problem(codes::E_PARSE, i, end, message);
        self.push(Tok::Bad, i, end);
    }

    /// `“so”` is a string with the wrong marks: the opening one stands from `start` to `from`. False when none closes it on
    /// its line.
    fn curly(&mut self, start: usize, from: usize) -> bool {
        let line = self.slice(from, self.line_end(from));
        let closing = |c: char| matches!(c, '\u{2019}' | '\u{201d}');
        let Some((inside, close)) = line
            .find(closing)
            .and_then(|n| Some((line.get(..n)?, line.get(n..)?.chars().next()?)))
        else {
            return false;
        };
        let end = from + inside.len() + close.len_utf8();
        let quoted = inside.replace('\\', "\\\\").replace('"', "\\\"");
        let message = "a string is written in straight double quotes";
        self.corrected(
            codes::E_PARSE,
            start,
            end,
            message.into(),
            format!("\"{quoted}\""),
        );
        self.push(Tok::Str(inside.into()), start, end);
        true
    }

    fn string(&mut self, quote: u8) {
        let start = self.at;
        if quote == b'"' && self.byte(start.wrapping_sub(1)).is_ascii_digit() {
            let message =
                "a quote mark directly after a digit is an inch mark, and this is not a length";
            self.problem(codes::E_PARSE, start, start + 1, message.into());
            return self.push(Tok::Bad, start, start + 1);
        }
        let stop = self.line_end(start);
        let mut value = String::new();
        let mut i = start + 1;
        let mut from = i;
        let closed = loop {
            if i >= stop {
                break false;
            }
            let c = self.byte(i);
            if c == quote {
                break true;
            }
            if c != b'\\' {
                i += 1;
                continue;
            }
            value.push_str(self.slice(from, i));
            let next = self.byte(i + 1);
            if i + 1 < stop && (next == b'"' || next == b'\\') {
                value.push(char::from(next));
                from = i + 2;
                i += 2;
            } else {
                let message = "the only escapes in a string are `\\\"` and `\\\\`";
                self.corrected(codes::E_PARSE, i, i + 1, message.into(), "\\\\".into());
                value.push('\\');
                from = i + 1;
                i += 1;
            }
        };
        if closed {
            value.push_str(self.slice(from, i));
            if quote == b'\'' {
                let quoted = value.replace('\\', "\\\\").replace('"', "\\\"");
                let message = "a string is written in double quotes";
                self.corrected(
                    codes::E_PARSE,
                    start,
                    i + 1,
                    message.into(),
                    format!("\"{quoted}\""),
                );
            }
            return self.push(Tok::Str(value), start, i + 1);
        }
        if quote == b'\'' {
            let message =
                "`'` is the foot mark, directly after a number; a string is written in double quotes";
            self.problem(codes::E_PARSE, start, start + 1, message.into());
            return self.push(Tok::Bad, start, start + 1);
        }
        // Never closed: the string is taken to end before the brackets that close the line.
        let line = self.slice(start + 1, stop);
        let kept = line
            .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '}' | ','));
        let end = start + 1 + kept.len();
        if from <= end {
            value.push_str(self.slice(from, end));
        }
        self.problem(
            codes::E_PARSE,
            start,
            end,
            "this string is not closed: a string ends with `\"` on the same line".into(),
        );
        self.push(Tok::Str(value), start, end);
    }

    fn hash(&mut self) {
        let i = self.at;
        let end = self.word_end(i + 1);
        let word = self.slice(i + 1, end);
        let hex = !word.is_empty() && word.bytes().all(|b| b.is_ascii_hexdigit());
        let statement = self.fresh && self.depth == 0 && !self.value;
        if hex && !statement && (word.len() == 6 || word.len() == 8) {
            return self.push(Tok::Color(color(word)), i, end);
        }
        // `#fff` where a value belongs is a colour with a mistake in it; anything else is a comment.
        let value_place = match self.out.tokens.last().map(|t| &t.tok) {
            Some(Tok::Punct(P::Colon | P::Assign | P::Comma | P::LParen | P::LBracket)) => {
                !self.fresh || self.value
            }
            Some(_) => false,
            None => self.value,
        };
        if value_place && !word.is_empty() {
            let message = "a colour is `#` and 6 or 8 hexadecimal digits";
            if hex && word.len() == 3 {
                let long: String = word.chars().flat_map(|c| [c, c]).collect();
                self.corrected(codes::E_PARSE, i, end, message.into(), format!("#{long}"));
                return self.push(Tok::Color(color(&long)), i, end);
            }
            self.problem(codes::E_PARSE, i, end, message.into());
            return self.push(Tok::Bad, i, end);
        }
        let mut text = i;
        while self.byte(text) == b'#' {
            text += 1;
        }
        let message = "a comment starts with `//`";
        self.corrected(codes::E_COMMENT, i, text, message.into(), "//".into());
        let stop = self.line_end(i);
        let body = self.slice(text, stop);
        self.comment(body, i, text + body.trim_end().len());
    }

    fn block_comment(&mut self) {
        let start = self.at;
        let inner = self.slice(start + 2, self.bytes.len());
        let (len, close) = inner.find("*/").map_or((inner.len(), 0), |n| (n, 2));
        let end = start + 2 + len;
        self.problem(
            codes::E_COMMENT,
            start,
            end + close,
            "a comment runs from `//` to the end of its line".into(),
        );
        if let Some(p) = self.out.problems.last_mut() {
            p.hard = false;
        }
        let mut from = start;
        for (n, line) in self.slice(start + 2, end).split('\n').enumerate() {
            if n > 0 {
                self.newline_at(from);
            }
            let to = if n == 0 { from + 2 } else { from } + line.len();
            if !line.trim().is_empty() {
                self.comment(line, from, to);
            }
            from = to + 1;
        }
        self.at = end + close;
    }

    /// Starts a line inside a block comment; `start` is its first byte.
    fn newline_at(&mut self, start: usize) {
        self.lines += 1;
        self.line_start = start;
        self.fresh = true;
    }

    // ---- Numbers ----

    /// `.5`, which is written `0.5`.
    fn bare_fraction(&mut self) {
        let i = self.at;
        let end = self.digits_end(i + 1);
        let message = "a number starts with a digit";
        self.corrected(codes::E_PARSE, i, i + 1, message.into(), "0.".into());
        let stop = self.word_end(end);
        match Unit::word(self.slice(end, stop)) {
            Some(Unit::Deg) => {
                let x = self.float(i, end);
                self.push(Tok::Angle(x.to_radians()), i, stop)
            }
            Some(_) => self.push_length(&format!("0{}", self.slice(i, stop)), i, stop),
            None => {
                let x = self.float(i, end);
                self.push(Tok::Number(x), i, end)
            }
        }
    }

    fn float(&self, from: usize, to: usize) -> f64 {
        self.slice(from, to).parse().unwrap_or(0.0)
    }

    /// Where the number written at `i` in one form ends, and whether it is a whole one.
    fn quantity(&self, i: usize, form: Form) -> Option<(usize, bool)> {
        let whole_end = self.digits_end(i);
        if whole_end == i {
            return None;
        }
        match form {
            Form::Plain => {
                let frac_end = self.digits_end(whole_end + 1);
                if self.byte(whole_end) == b'.' && frac_end > whole_end + 1 {
                    Some((frac_end, false))
                } else {
                    Some((whole_end, true))
                }
            }
            Form::Fraction => {
                let den_end = self.digits_end(whole_end + 1);
                let den = self.slice(whole_end + 1, den_end);
                // `1/0in` is a division by a length.
                let some = den.bytes().any(|b| b != b'0');
                (self.byte(whole_end) == b'/' && some).then_some((den_end, false))
            }
            Form::Mixed => {
                let next = self.blanks_end(whole_end);
                if next == whole_end {
                    return None;
                }
                self.quantity(next, Form::Fraction)
            }
        }
    }

    /// A number and its unit at `i`. With `spaced`, the unit may be separated by white space.
    fn part(&self, i: usize, spaced: bool) -> Option<Part> {
        for form in [Form::Mixed, Form::Fraction, Form::Plain] {
            let Some((number_end, whole)) = self.quantity(i, form) else {
                continue;
            };
            let from = if spaced {
                self.blanks_end(number_end)
            } else {
                number_end
            };
            let (unit, end) = match self.byte(from) {
                b'\'' if from == number_end => (Some(Unit::FtMark), from + 1),
                b'"' if from == number_end => (Some(Unit::InMark), from + 1),
                _ => {
                    let end = self.word_end(from);
                    (Unit::word(self.slice(from, end)), end)
                }
            };
            if let Some(unit) = unit {
                return Some(Part {
                    form,
                    number_end,
                    end,
                    unit,
                    spaced: from > number_end,
                    whole,
                });
            }
        }
        None
    }

    /// The number and unit of a part as they should be written.
    fn part_text(&self, i: usize, part: &Part) -> String {
        format!("{}{}", self.slice(i, part.number_end), part.unit.text())
    }

    /// `6 in` stands for six inches, but in `at 0 in shell.south` the `in` begins a clause: what follows decides.
    fn begins_clause(&self, part: &Part) -> bool {
        if part.unit != Unit::In || !part.spaced {
            return false;
        }
        let at = self.blanks_end(part.end);
        let word = self.slice(at, self.word_end(at));
        let next = self.byte(at);
        let value = next.is_ascii_alphanumeric() || matches!(next, b'_' | b'(' | b'[' | b'@');
        // `at 6 in facing north`: a clause cannot begin with another one, or with the middle of an expression.
        value && relation(word).is_none() && !matches!(word, "and" | "or" | "then" | "else" | "if")
    }

    /// The word after the unit is followed by a colon: it is the key of a field.
    fn is_key(&self, part: &Part) -> bool {
        part.spaced && self.byte(self.blanks_end(part.end)) == b':'
    }

    fn number(&mut self) {
        let i = self.at;
        let part = self.part(i, false).or_else(|| {
            self.part(i, true)
                .filter(|p| !self.begins_clause(p) && !self.is_key(p))
        });
        match part {
            Some(part) if part.unit == Unit::Deg => self.angle(i, part),
            Some(part) => self.length(i, part),
            None => self.plain_number(i),
        }
    }

    fn angle(&mut self, i: usize, part: Part) {
        let fixed = self.part_text(i, &part);
        if part.spaced {
            self.unit_space(i, part.end, fixed);
        }
        if part.form == Form::Plain {
            let x = self.float(i, part.number_end);
            return self.push(Tok::Angle(x.to_radians()), i, part.end);
        }
        let message = "an angle is a whole number or a decimal followed by `deg`";
        self.problem(codes::E_PARSE, i, part.end, message.into());
        self.push(Tok::Bad, i, part.end)
    }

    fn unit_space(&mut self, from: usize, to: usize, fixed: String) {
        let message = format!(
            "a unit follows its number without a space: `{}`",
            fixed.trim_end()
        );
        self.corrected(codes::E_UNIT_SPACE, from, to, message, fixed);
    }

    /// The inches that complete `feet`: directly after a foot mark, after white space, or after a hyphen with no spaces.
    /// Returns where they start.
    fn inches(&self, feet: &Part) -> Option<(usize, Part)> {
        if !feet.unit.is_feet() || !feet.whole {
            return None;
        }
        let blanks = self.blanks_end(feet.end);
        let at = match self.byte(feet.end) {
            b'-' => feet.end + 1,
            _ => blanks,
        };
        let part = self
            .part(at, false)
            .or_else(|| self.part(at, true).filter(|_| at == blanks))?;
        part.unit.is_inches().then_some((at, part))
    }

    fn length(&mut self, i: usize, part: Part) {
        let Some((at, inches)) = self.inches(&part) else {
            let text = self.part_text(i, &part);
            if part.spaced {
                self.unit_space(i, part.end, text.clone());
            }
            return self.push_length(&text, i, part.end);
        };
        let mut text = self.slice(i, inches.end).to_string();
        if part.unit.is_mark() != inches.unit.is_mark() {
            let (f, n) = (
                self.slice(i, part.number_end),
                self.slice(at, inches.number_end),
            );
            text = format!("{f}'-{n}\"");
            let message =
                format!("a length uses marks or letters, not both: `{text}` or `{f}ft {n}in`");
            self.corrected(codes::E_PARSE, i, inches.end, message, text.clone());
        } else if part.spaced || inches.spaced {
            text = format!(
                "{} {}",
                self.part_text(i, &part),
                self.part_text(at, &inches)
            );
            self.unit_space(i, inches.end, text.clone());
        }
        self.push_length(&text, i, inches.end);
    }

    /// Ends the length at `from..to`, which `text` spells as it should be written. What it is worth, `parse_length` says.
    fn push_length(&mut self, text: &str, from: usize, to: usize) {
        // Between its parts a literal has spaces; here they may be tabs.
        let text = text.replace('\t', " ");
        match parse_length(&text) {
            Ok(len) => self.push(Tok::Len(len), from, to),
            Err(_) => {
                let message = if text.contains('/') {
                    "a whole number stands before a fraction only in inches, and the fraction is below one: `6 1/2in`"
                } else {
                    "this length is larger than can be kept"
                };
                self.problem(codes::E_PARSE, from, to, message.into());
                self.push(Tok::Bad, from, to)
            }
        }
    }

    /// A number that is not a length: a count, a decimal, a percentage or a ratio.
    fn plain_number(&mut self, i: usize) {
        let whole_end = self.digits_end(i);
        let frac_end = self.digits_end(whole_end + 1);
        let end = if self.byte(whole_end) == b'.' && frac_end > whole_end + 1 {
            frac_end
        } else {
            whole_end
        };
        let x = self.float(i, end);
        if self.byte(end) == b'%' {
            return self.push(Tok::Percent(x / 100.0), i, end + 1);
        }
        if self.byte(end) == b':' && self.byte(end + 1).is_ascii_digit() {
            return self.ratio(i, end);
        }
        if self
            .text
            .get(end..)
            .is_some_and(|t| t.starts_with('\u{b0}'))
        {
            let message = "an angle is written with `deg`";
            let stop = end + '\u{b0}'.len_utf8();
            self.corrected(codes::E_PARSE, end, stop, message.into(), "deg".into());
            return self.push(Tok::Angle(x.to_radians()), i, stop);
        }
        let blank = self.blanks_end(end);
        let stop = self.word_end(blank);
        let word = self.slice(blank, stop);
        if let Some(unit) =
            Unit::long_word(word).filter(|_| self.byte(self.blanks_end(stop)) != b':')
        {
            let fixed = format!("{}{}", self.slice(i, end), unit.text());
            let message = format!("`{word}` is written `{}`: `{fixed}`", unit.text());
            self.corrected(codes::E_PARSE, i, stop, message, fixed.clone());
            if unit == Unit::Deg {
                return self.push(Tok::Angle(x.to_radians()), i, stop);
            }
            return self.push_length(&fixed, i, stop);
        }
        if blank == end && !word.is_empty() {
            let message = format!(
                "`{word}` is not a unit: a length ends in `m`, `cm`, `mm`, `ft` or `in`, an angle in `deg`"
            );
            self.problem(codes::E_PARSE, i, stop, message);
            return self.push(Tok::Bad, i, stop);
        }
        if end == frac_end {
            return self.push(Tok::Number(x), i, end);
        }
        match self.slice(i, end).parse::<i64>() {
            Ok(n) => self.push(Tok::Int(n), i, end),
            Err(_) => {
                self.problem(codes::E_PARSE, i, end, "this number is too large".into());
                self.push(Tok::Bad, i, end)
            }
        }
    }

    /// `10:12`; `end` is where the first number ends.
    fn ratio(&mut self, i: usize, end: usize) {
        let second = end + 1;
        let whole_end = self.digits_end(second);
        let frac_end = self.digits_end(whole_end + 1);
        let stop = if self.byte(whole_end) == b'.' && frac_end > whole_end + 1 {
            frac_end
        } else {
            whole_end
        };
        let tail = self.word_end(stop);
        let more = self.byte(tail) == b':' && self.byte(tail + 1).is_ascii_digit();
        if tail > stop || more || matches!(self.byte(tail), b'\'' | b'"' | b'%') {
            let mut bad = tail;
            while matches!(self.byte(bad), b':' | b'\'' | b'"' | b'%')
                || self.byte(bad).is_ascii_alphanumeric()
            {
                bad += 1;
            }
            let message = "a ratio is two plain numbers, as in `10:12` or `1:50`";
            self.problem(codes::E_PARSE, i, bad, message.into());
            return self.push(Tok::Bad, i, bad);
        }
        let (a, b) = (self.float(i, end), self.float(second, stop));
        self.push(Tok::Ratio(a, b), i, stop);
    }
}

/// The channels of 6 or 8 hexadecimal digits; a colour without an alpha is opaque.
fn color(hex: &str) -> [u8; 4] {
    let mut out = [0, 0, 0, 255];
    for (n, channel) in out.iter_mut().enumerate() {
        if let Some(v) = hex
            .get(2 * n..2 * n + 2)
            .and_then(|t| u8::from_str_radix(t, 16).ok())
        {
            *channel = v;
        }
    }
    out
}
