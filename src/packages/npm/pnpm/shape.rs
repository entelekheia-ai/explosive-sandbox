// SPDX-License-Identifier: Apache-2.0
//! The YAML that pnpm writes, and no other: a map at each line, two spaces deeper for each step, and a value that ends on its own line but for
//! a block of text. YAML has many more ways to write the same, and a line that is a key in one of them is a part of a text in another. So what
//! is not written in this one way is not read at all.

use std::collections::HashSet;

/// The most maps and lists in each other, the outermost map one of them. Each costs many times the sign that opens it.
const MAX_LEVELS: usize = 64;

/// What is at a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Value<'a> {
    /// A map or a list on the lines below, or nothing.
    Open,
    /// A word, without its quotes.
    Word(&'a str),
    /// A map or a list on this one line, as it is written.
    Inline(&'a str),
    /// A block of text, or a word with an escape in it. What it says is not read.
    Text,
}

/// The keys of one map, or the items of one list.
struct Level<'a> {
    indent: usize,
    is_list: bool,
    /// Those met so far.
    met: HashSet<&'a str>,
    /// The last of them.
    key: &'a str,
}

/// The lines of a block of text, of which a head was read.
struct Block {
    /// The indent of what has it: all its lines are deeper.
    above: usize,
    /// The indent of the lines, as far as it is known, and whether it is known for good: by the head, or by the first line that is not blank.
    indent: usize,
    is_known: bool,
}

impl Block {
    fn new(above: usize, head: &str) -> Block {
        let deep = head.chars().find_map(|c| c.to_digit(10));
        Block {
            above,
            indent: above + deep.unwrap_or(1) as usize,
            is_known: deep.is_some(),
        }
    }

    /// Whether a line with this indent is one of them; `None` for one that ends between them and what has them.
    fn has(&mut self, indent: usize, is_blank: bool) -> Option<bool> {
        if !self.is_known {
            // A line above it that does not go deeper than what has them is no first line.
            self.indent = self.indent.max(indent);
            self.is_known = !is_blank;
        }
        match indent {
            _ if is_blank || indent >= self.indent => Some(true),
            _ if indent <= self.above => Some(false),
            _ => None,
        }
    }
}

impl Level<'_> {
    fn new(indent: usize, is_list: bool) -> Self {
        Level {
            indent,
            is_list,
            met: HashSet::new(),
            key: "-",
        }
    }
}

/// Gives `each` every key of `text` with what is at it, by the keys above it and its own; an item of a list has the key `-`.
/// `None` when any line is not as pnpm writes one, a map has a key twice, or there are more than [`MAX_LEVELS`]: what `each` was given then counts for nothing.
pub(super) fn read<'a>(text: &'a str, each: &mut dyn FnMut(&[&'a str], Value<'a>)) -> Option<()> {
    // A tab, a CR alone and a mark of byte order are blanks or ends of a line to some readers.
    let is_odd = |c: char| c.is_control() && c != '\n' || c == '\u{feff}';
    if text.contains(is_odd) {
        return None;
    }
    let mut levels = vec![Level::new(0, false)];
    let push = |levels: &mut Vec<Level<'a>>, indent, is_list| {
        let fits = levels.len() < MAX_LEVELS;
        fits.then(|| levels.push(Level::new(indent, is_list)))
    };
    // Whether the line before can have lines below it that are its own.
    let mut is_open = false;
    let mut block: Option<Block> = None;
    for line in text.split('\n') {
        let mut rest = line.trim_start_matches(' ');
        let mut indent = line.len() - rest.len();
        if let Some(block) = &mut block
            && block.has(indent, rest.is_empty())?
        {
            continue;
        }
        block = None;
        if line.is_empty() {
            continue;
        }
        while levels.last()?.indent > indent {
            levels.pop();
            is_open = false;
        }
        let top = levels.last()?.indent;
        if top < indent {
            (is_open && indent == top + 2).then_some(())?;
            push(&mut levels, indent, rest.starts_with("- "))?;
        }
        is_open = false;
        let mut is_item = false;
        // A list in a list starts on the same line.
        while let Some(item) = rest.strip_prefix("- ") {
            if is_item {
                push(&mut levels, indent, true)?;
            }
            levels.last()?.is_list.then_some(())?;
            (rest, indent, is_item) = (item, indent + 2, true);
        }
        let found = match key(rest) {
            None if is_item => {
                if value(rest)? == Value::Text && !rest.starts_with(['\'', '"']) {
                    block = Some(Block::new(indent - 2, rest));
                }
                continue;
            }
            found => found?,
        };
        if is_item {
            push(&mut levels, indent, false)?;
        }
        let level = levels.last_mut()?;
        (!level.is_list && level.met.insert(found.0)).then_some(())?;
        level.key = found.0;
        let of = value(found.1)?;
        is_open = of == Value::Open;
        if found.1.starts_with(['|', '>']) {
            block = Some(Block::new(indent, found.1));
        }
        let path: Vec<&str> = levels.iter().map(|level| level.key).collect();
        each(&path, of);
    }
    Some(())
}

/// The key that `line` starts with, and what is after it. `None` when it has none, or one that pnpm writes in another way.
fn key(line: &str) -> Option<(&str, &str)> {
    let (key, rest) = if line.starts_with(['\'', '"']) {
        let (key, rest) = quoted(line)?;
        (key?, rest.strip_prefix(':')?)
    } else {
        let end = line.find(": ").or(line.strip_suffix(':').map(str::len))?;
        // The first adds the keys of another map, and the other is nothing.
        let is_plain = is_word(&line[..end]) && !line.starts_with(['<', '~']);
        is_plain.then(|| (&line[..end], &line[end + 1..]))?
    };
    match rest {
        "" => Some((key, "")),
        _ => Some((key, rest.strip_prefix(' ').filter(|rest| !rest.is_empty())?)),
    }
}

/// What `text`, all that is on the line after its key, is; `None` when it does not end there or could be read in another way.
fn value(text: &str) -> Option<Value<'_>> {
    match text.chars().next() {
        None => Some(Value::Open),
        Some('|' | '>') => {
            let mut marks: Vec<char> = text[1..].chars().collect();
            marks.sort_unstable();
            // How the last line ends, and how deep the lines are, in any order.
            let is_head = matches!(
                marks[..],
                [] | ['+' | '-' | '1'..='9'] | ['+' | '-', '1'..='9']
            );
            is_head.then_some(Value::Text)
        }
        Some('\'' | '"') => {
            let (word, rest) = quoted(text)?;
            rest.is_empty()
                .then(|| word.map_or(Value::Text, Value::Word))
        }
        Some('{' | '[') => is_inline(text).then_some(Value::Inline(text)),
        Some(_) => {
            let is_one = is_word(text) && !text.contains(": ") && !text.ends_with(':');
            is_one.then_some(Value::Word(text))
        }
    }
}

/// Whether `text` is a word with no quotes, that no reader takes for anything else.
fn is_word(text: &str) -> bool {
    !text.starts_with(|c: char| c == ' ' || "&*!|>%@`#?,[]{}'\"-:=".contains(c))
        && !text.is_empty()
        && !text.ends_with(' ')
        && !text.contains(" #")
}

/// The word between the quotes that `text` starts with, and what is after them. The word is `None` when it has an escape; all is `None` when the
/// quotes do not end.
fn quoted(text: &str) -> Option<(Option<&str>, &str)> {
    let quote = text.chars().next()?;
    let (mut is_plain, mut at) = (true, 1);
    loop {
        let rest = &text[at..];
        let c = rest.chars().next()?;
        let next = rest[c.len_utf8()..].chars().next();
        if c == quote && (quote == '"' || next != Some(quote)) {
            return Some((is_plain.then_some(&text[1..at]), &rest[1..]));
        }
        at += c.len_utf8();
        if c == quote || c == '\\' && quote == '"' {
            is_plain = false;
            at += next?.len_utf8();
        }
    }
}

/// Whether `text` is one map or one list to its end, with no mark in it that could make it another.
fn is_inline(text: &str) -> bool {
    let mut open = Vec::new();
    // Where a word can start, where only a comma or an end can follow, and whether the item has its colon.
    let (mut is_start, mut is_done, mut is_pair) = (true, false, false);
    let (mut rest, mut before) = (text, ' ');
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        match c {
            '{' | '[' if is_start && open.len() < MAX_LEVELS => {
                open.push(if c == '{' { '}' } else { ']' });
                is_pair = false;
            }
            '}' | ']' => {
                if open.pop() != Some(c) {
                    return false;
                }
                if open.is_empty() {
                    return after.is_empty();
                }
                (is_start, is_done, is_pair) = (false, true, true);
            }
            '\'' | '"' if is_start => {
                let Some((_, end)) = quoted(rest) else {
                    return false;
                };
                (rest, is_start, is_done, before) = (end, false, true, c);
                continue;
            }
            ',' if !is_start => (is_start, is_done, is_pair) = (true, false, false),
            ':' if after.starts_with(' ') && !is_start && !is_pair => {
                (is_start, is_done, is_pair) = (true, false, true);
            }
            ' ' => {}
            _ if is_done || c == ':' && after.starts_with(' ') || c == '#' && before == ' ' => {
                return false;
            }
            ',' | '{' | '[' | '\'' | '"' => return false,
            _ if is_start && "&*!|>%@`?-:=<".contains(c) => return false,
            _ => is_start = false,
        }
        (rest, before) = (after, c);
    }
    false
}

#[cfg(test)]
mod tests;
