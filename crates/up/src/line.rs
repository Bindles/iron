//! Line-based helpers shared by the UP, Ruby and Python subsets.
//!
//! The three text forms use canonical line-oriented templates. Blank lines are
//! ignored. Full-line comments are collected by the parser and attached to the
//! next tree node. Trailing comments and comments with no node are refused so
//! no source is lost on a round trip.

use crate::ast::{Literal, ParseError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Blank,
    Comment { text: String, line: usize },
    Code { text: String, line: usize },
}

pub fn tokenize_hash_source(source: &str, language: &str) -> Result<Vec<Event>, ParseError> {
    let mut events = Vec::new();
    for (index, raw) in source.lines().enumerate() {
        let line_no = index + 1;
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            events.push(Event::Blank);
            continue;
        }
        if let Some(after) = trimmed.strip_prefix('#') {
            let text = after.strip_prefix(' ').unwrap_or(after);
            events.push(Event::Comment {
                text: text.trim_end().to_string(),
                line: line_no,
            });
            continue;
        }
        if line_has_inline_comment(line) {
            return Err(ParseError::new(format!(
                "{language} outside Iron core v0: line {line_no} has a trailing comment or `#` outside a string"
            ))
            .at_line(line_no));
        }
        events.push(Event::Code {
            text: trimmed.to_string(),
            line: line_no,
        });
    }
    Ok(events)
}

fn line_has_inline_comment(line: &str) -> bool {
    let mut in_string = false;
    let mut escaped = false;
    for ch in line.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
        } else if ch == '#' {
            return true;
        }
    }
    false
}

pub struct Cursor {
    events: Vec<Event>,
    pos: usize,
    eof_line: usize,
    last_line: usize,
}

impl Cursor {
    pub fn new(events: Vec<Event>, eof_line: usize) -> Self {
        Self {
            events,
            pos: 0,
            eof_line,
            last_line: 0,
        }
    }

    /// The line of the last source line the parser read, or 0 before any.
    pub fn last_line(&self) -> usize {
        self.last_line
    }

    fn skip_blank(&mut self) {
        while matches!(self.events.get(self.pos), Some(Event::Blank)) {
            self.pos += 1;
        }
    }

    /// Comments that precede the next node. Blank lines are ignored.
    pub fn take_comments(&mut self) -> Vec<String> {
        let mut comments = Vec::new();
        loop {
            self.skip_blank();
            match self.events.get(self.pos) {
                Some(Event::Comment { text, line }) => {
                    self.last_line = *line;
                    comments.push(text.clone());
                    self.pos += 1;
                }
                _ => break,
            }
        }
        comments
    }

    pub fn next_code(&mut self, context: &str) -> Result<String, ParseError> {
        self.skip_blank();
        match self.events.get(self.pos) {
            Some(Event::Code { text, line }) => {
                let text = text.clone();
                self.last_line = *line;
                self.pos += 1;
                Ok(text)
            }
            Some(Event::Comment { line, .. }) => Err(ParseError::new(format!(
                "Iron core v0: comment is not attached to a supported node while reading {context}"
            ))
            .at_line(*line)),
            _ => Err(ParseError::new(format!(
                "Iron core v0: expected {context}, found end of file"
            ))
            .at_line(self.eof_line)),
        }
    }

    pub fn expect_code(&mut self, expected: &str, context: &str) -> Result<(), ParseError> {
        let line = self.next_code(context)?;
        if line != expected {
            return Err(ParseError::new(format!(
                "Iron core v0: expected `{expected}` for {context}, found `{line}`"
            )));
        }
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), ParseError> {
        self.skip_blank();
        match self.events.get(self.pos) {
            None | Some(Event::Blank) => Ok(()),
            Some(Event::Comment { line, .. }) => Err(ParseError::new(
                "Iron core v0: comment is not attached to a supported node at end of file",
            )
            .at_line(*line)),
            Some(Event::Code {
                text: line,
                line: number,
            }) => {
                self.last_line = *number;
                Err(ParseError::new(format!(
                    "Iron core v0: extra line outside the supported core: `{line}`"
                ))
                .at_line(*number))
            }
        }
    }

    /// A leading comment block followed by a blank line is the program comment.
    /// A leading comment block directly before the first declaration belongs to
    /// that declaration (the model), which is returned as the second value.
    pub fn take_program_comments(&mut self) -> (Vec<String>, Option<Vec<String>>) {
        self.skip_blank();
        let mut block = Vec::new();
        while let Some(Event::Comment { text, line }) = self.events.get(self.pos) {
            self.last_line = *line;
            block.push(text.clone());
            self.pos += 1;
        }
        if block.is_empty() {
            (Vec::new(), None)
        } else if matches!(self.events.get(self.pos), Some(Event::Blank)) {
            (block, None)
        } else {
            (Vec::new(), Some(block))
        }
    }

    pub fn model_comments(forced: Option<Vec<String>>, cursor: &mut Cursor) -> Vec<String> {
        forced.unwrap_or_else(|| cursor.take_comments())
    }

    pub fn at_end(&mut self) -> bool {
        self.skip_blank();
        self.pos >= self.events.len()
    }

    /// The next code line without consuming it, when the next event is code.
    pub fn peek_code(&mut self) -> Option<String> {
        self.skip_blank();
        match self.events.get(self.pos) {
            Some(Event::Code { text, .. }) => Some(text.clone()),
            _ => None,
        }
    }

    /// The next code line without consuming anything, skipping blank lines
    /// and comments.
    pub fn peek_code_past_comments(&self) -> Option<String> {
        for event in &self.events[self.pos..] {
            match event {
                Event::Blank | Event::Comment { .. } => continue,
                Event::Code { text, .. } => return Some(text.clone()),
            }
        }
        None
    }
}

pub fn reject_unowned(comments: &[String], context: &str) -> Result<(), ParseError> {
    if comments.is_empty() {
        Ok(())
    } else {
        Err(ParseError::new(format!(
            "Iron core v0: comment is not attached to a supported node before {context}"
        )))
    }
}

pub fn push_comments(out: &mut String, indent: &str, comments: &[String], marker: &str) {
    for comment in comments {
        out.push_str(indent);
        out.push_str(marker);
        if !comment.is_empty() {
            out.push(' ');
            out.push_str(comment);
        }
        out.push('\n');
    }
}

/// Quote a string as a double-quoted literal for UP, Ruby, Python and Rust.
/// Only the escapes used by the core subset are emitted.
pub fn quote_double(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Parse one double-quoted literal at the start of `input`.
/// Returns the decoded value and the byte offset after the closing quote.
pub fn parse_double_quoted(input: &str) -> Result<(String, usize), ParseError> {
    let mut chars = input.char_indices();
    match chars.next() {
        Some((_, '"')) => {}
        _ => {
            return Err(ParseError::new(
                "Iron core v0: expected a double-quoted string literal",
            ))
        }
    }
    let mut out = String::new();
    let mut escaped = false;
    for (index, ch) in chars {
        if escaped {
            match ch {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => {
                    return Err(ParseError::new(format!(
                        "Iron core v0: string escape `\\{other}` is outside the core"
                    )))
                }
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Ok((out, index + ch.len_utf8()));
        } else {
            out.push(ch);
        }
    }
    Err(ParseError::new(
        "Iron core v0: unterminated double-quoted string literal",
    ))
}

/// Parse a whole double-quoted string literal.
pub fn parse_quoted_exact(input: &str) -> Result<String, ParseError> {
    let (value, end) = parse_double_quoted(input)?;
    if end != input.len() {
        return Err(ParseError::new(format!(
            "Iron core v0: unexpected text after string literal: `{}`",
            &input[end..]
        )));
    }
    Ok(value)
}

pub fn expect_prefix<'a>(
    line: &'a str,
    prefix: &str,
    context: &str,
) -> Result<&'a str, ParseError> {
    line.strip_prefix(prefix)
        .ok_or_else(|| ParseError::new(format!("Iron core v0: expected {context}, found `{line}`")))
}

pub fn expect_suffix<'a>(
    line: &'a str,
    suffix: &str,
    context: &str,
) -> Result<&'a str, ParseError> {
    line.strip_suffix(suffix)
        .ok_or_else(|| ParseError::new(format!("Iron core v0: expected {context}, found `{line}`")))
}

/// Parse a literal for the line-based text forms (UP, Ruby, Python).
/// `python_bools` makes `True` and `False` valid boolean words.
pub fn parse_line_literal(input: &str, python_bools: bool) -> Result<Literal, ParseError> {
    let input = input.trim();
    if input == "true" || (python_bools && input == "True") {
        return Ok(Literal::Bool(true));
    }
    if input == "false" || (python_bools && input == "False") {
        return Ok(Literal::Bool(false));
    }
    if input.starts_with('"') {
        return parse_quoted_exact(input).map(Literal::String);
    }
    if let Ok(value) = input.parse::<i64>() {
        if value.to_string() == input {
            return Ok(Literal::Integer(value));
        }
    }
    Err(ParseError::new(format!(
        "Iron core v0: `{input}` is not a supported literal"
    )))
}

/// Take one quoted string that starts at the beginning of `input`, returning
/// the decoded string and the remaining text.
pub fn split_leading_quoted(input: &str) -> Result<(String, &str), ParseError> {
    let (value, end) = parse_double_quoted(input)?;
    Ok((value, &input[end..]))
}
