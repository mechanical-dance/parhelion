//! What can be folded: the lines a block covers after its first one. From the syntax tree where
//! the language has one, from the indentation otherwise.

use std::{collections::BTreeMap, ops::Range};

use helix_core::{tree_sitter::Node, Layer, RopeSlice, Syntax};
use helix_stdx::rope::RopeSliceExt;

/// A block by its lines. Folding it hides all but the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub first: usize,
    pub last: usize,
}

/// Every block, by first line. There is one for a line at most.
pub fn all(text: RopeSlice, syntax: Option<&Syntax>) -> Vec<Block> {
    match syntax {
        Some(syntax) => {
            let whole = 0..text.len_bytes() as u32;
            from_tree(text, syntax, std::slice::from_ref(&whole))
        }
        None => from_indent(text),
    }
}

/// Those of these lines that a block starts on. The runs of lines are sorted and apart. Nothing
/// else in the file is looked at, so this is quick enough to do while scrolling.
pub fn starts(text: RopeSlice, syntax: Option<&Syntax>, lines: &[Range<usize>]) -> Vec<usize> {
    let Some(syntax) = syntax else {
        let lines = lines.iter().cloned().flatten();
        return lines.filter(|&line| goes_in(text, line)).collect();
    };
    let want: Vec<_> = lines
        .iter()
        .map(|lines| bytes(text, lines.clone()))
        .collect();
    let blocks = from_tree(text, syntax, &want).into_iter();
    let wanted = |line: &usize| {
        let next = lines.partition_point(|lines| lines.end <= *line);
        lines.get(next).is_some_and(|lines| lines.contains(line))
    };
    blocks.map(|b| b.first).filter(wanted).collect()
}

fn bytes(text: RopeSlice, lines: Range<usize>) -> Range<u32> {
    let start = text.line_to_byte(lines.start) as u32;
    let end = text.line_to_byte(lines.end.min(text.len_lines())) as u32;
    // The last line can be empty.
    start..end.max(start + 1)
}

/// The blocks that a line is in, from the inside out.
pub fn around(text: RopeSlice, syntax: Option<&Syntax>, line: usize) -> Vec<Block> {
    let mut blocks = match syntax {
        Some(syntax) => from_tree(text, syntax, &[bytes(text, line..line + 1)]),
        None => from_indent(text),
    };
    blocks.retain(|b| b.first <= line && line <= b.last);
    blocks.reverse();
    blocks
}

/// Leave out what has nothing to hide, and a last line without a line break, which can't be
/// hidden.
fn block(text: RopeSlice, first: usize, last: usize) -> Option<Block> {
    let last = last.min(text.len_lines().saturating_sub(2));
    (first < last).then_some(Block { first, last })
}

/// Whether there is only the end of something in this text, such as `});`.
fn closes(text: RopeSlice) -> bool {
    text.chars()
        .all(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';'))
}

// ---------------------------------------------------------------- the syntax tree

/// What starts on a line and goes on below it.
#[derive(Default)]
struct Starts {
    /// The start and end of the outermost node that starts on the line.
    whole: Option<(usize, usize)>,
    /// The end of what the bracket at the end of the line opens.
    bracket: Option<usize>,
}

/// These follow the block they belong to and have one of their own, like the `else` of an `if`.
const NEXT_PART: [&str; 8] = [
    "else", "elif", "elsif", "except", "catch", "finally", "rescue", "ensure",
];

struct Walk<'a> {
    text: RopeSlice<'a>,
    syntax: &'a Syntax,
    /// Only nodes that touch these bytes matter. Sorted and apart.
    want: &'a [Range<u32>],
    found: BTreeMap<usize, Starts>,
}

fn from_tree(text: RopeSlice, syntax: &Syntax, want: &[Range<u32>]) -> Vec<Block> {
    let mut walk = Walk {
        text,
        syntax,
        want,
        found: BTreeMap::new(),
    };
    walk.layer(syntax.root_layer(), 0..u32::MAX);
    let mut blocks = Vec::new();
    for (&first, starts) in &walk.found {
        let whole = starts.whole.map(|(_, end)| walk.end(end));
        let last = match starts.bracket.or_else(|| walk.bracket(first)) {
            // `foo(` to `) {`: there is more after the bracket that closes, and what the line
            // starts with goes on to another one.
            Some(at)
                if !closes(walk.after(at))
                    && whole.is_some_and(|last| last != text.byte_to_line(at))
                    && starts.whole.is_some_and(|(start, _)| walk.is_first(start)) =>
            {
                whole
            }
            Some(at) => Some(walk.end(at)),
            None => whole,
        };
        blocks.extend(last.and_then(|last| block(text, first, last)));
    }
    blocks
}

impl<'a> Walk<'a> {
    fn line(&self, byte: u32) -> usize {
        self.text.byte_to_line(byte as usize)
    }

    /// Whether any of the wanted bytes are in these.
    fn wants(&self, start: u32, end: u32) -> bool {
        let next = self.want.partition_point(|want| want.end <= start);
        start < end && self.want.get(next).is_some_and(|want| want.start < end)
    }

    /// Whether nothing but blanks is on the line before this.
    fn is_first(&self, byte: usize) -> bool {
        let start = self.text.line_to_byte(self.text.byte_to_line(byte));
        let mut before = self.text.byte_slice(start..byte).chars();
        before.all(char::is_whitespace)
    }

    /// The byte after the last character of a node that isn't blank.
    fn trimmed(&self, node: &Node) -> usize {
        let (start, end) = (node.start_byte() as usize, node.end_byte() as usize);
        let end = end.min(self.text.len_bytes());
        let blank = self
            .text
            .byte_slice(start..end)
            .chars_at(self.text.byte_slice(start..end).len_chars());
        let blank = blank.reversed().take_while(|c| c.is_whitespace());
        end - blank.map(char::len_utf8).sum::<usize>()
    }

    /// The rest of the line that a node ends on.
    fn after(&self, end: usize) -> RopeSlice<'a> {
        let line = self.text.byte_to_line(end);
        self.text.byte_slice(end..self.text.line_to_byte(line + 1))
    }

    /// The last line of a node, unless there is more on that line than ends of things.
    fn end(&self, end: usize) -> usize {
        let line = self.text.byte_to_line(end);
        line - !closes(self.after(end)) as usize
    }

    /// The end of what the bracket at the end of a line opens, when the walk didn't get there.
    fn bracket(&self, line: usize) -> Option<usize> {
        let at = self.text.line_to_byte(line) + open_bracket(self.text.line(line))?;
        let at = at as u32;
        let mut node = self.syntax.descendant_for_byte_range(at, at + 1)?;
        while let Some(around) = node.parent().filter(|node| node.start_byte() == at) {
            node = around;
        }
        let end = self.trimmed(&node);
        (self.text.byte_to_line(end) > line).then_some(end)
    }

    /// The nodes of a layer that lie inside `within`, and those of the layers in it. A layer can
    /// be made of pieces from all over the file, and a node across several isn't one block.
    fn layer(&mut self, layer: Layer, within: Range<u32>) {
        let data = self.syntax.layer(layer);
        if let Some(tree) = data.tree() {
            self.node(tree.root_node(), &within, true);
        }
        let (Some(first), Some(last)) = (self.want.first(), self.want.last()) else {
            return;
        };
        let from = first.start.max(within.start);
        let to = last.end.min(within.end);
        for injection in data.injections_at_byte_idx(from) {
            let range = injection.range.start..injection.range.end;
            if range.start >= to {
                break;
            }
            let end = range.end.min(self.text.len_bytes() as u32);
            if self.wants(range.start, end) && self.line(range.start) < self.line(end) {
                self.layer(injection.layer, range);
            }
        }
    }

    fn node(&mut self, node: Node<'a>, within: &Range<u32>, root: bool) {
        // Trees can be deep, so this keeps its own stack.
        let mut left = vec![(node, root)];
        while let Some((node, root)) = left.pop() {
            let (start, end) = (node.start_byte(), node.end_byte());
            if !self.wants(start.max(within.start), end.min(within.end))
                || self.line(start) == self.line(end)
            {
                continue;
            }
            if !root && within.start <= start && end <= within.end && node.kind() != "ERROR" {
                self.starts(&node);
            }
            left.extend(node.children().map(|child| (child, false)));
        }
    }

    fn starts(&mut self, node: &Node) {
        let start = node.start_byte() as usize;
        let first = self.text.byte_to_line(start);
        let end = self.trimmed(node);
        if self.text.byte_to_line(end) == first {
            return;
        }
        let line = self.text.line(first);
        let column = start - self.text.line_to_byte(first);
        let opens = open_bracket(line) == Some(column);
        // Nodes come from the outside in, so the first one is the outermost.
        if opens {
            let found = self.found.entry(first).or_default();
            found.bracket.get_or_insert(end);
            found.whole.get_or_insert((start, end));
            return;
        }
        let whole = self.found.get(&first).and_then(|found| found.whole);
        if whole.is_none() && !is_list(self, node) {
            self.found.entry(first).or_default().whole = Some((start, end));
        } else if whole.is_none_or(|(at, _)| at != start) {
            return;
        }
        let part = node.children().find(|child| {
            NEXT_PART.iter().any(|part| child.kind().starts_with(part))
                && self.line(child.start_byte()) > first
        });
        if let Some(part) = part {
            // The end of the line before.
            let line = self.line(part.start_byte());
            let end = self.text.line_to_byte(line) - 1;
            self.found.entry(first).or_default().whole = Some((start, end));
        }
    }
}

/// Where the bracket is that a line ends with, if it opens something.
fn open_bracket(line: RopeSlice) -> Option<usize> {
    let at = line.last_non_whitespace_char()?;
    matches!(line.char(at), '{' | '(' | '[').then(|| line.char_to_byte(at))
}

/// Whether a node is only things below each other, like the statements of a function. It starts
/// where the first of them does, but folding that one must not hide the others.
fn is_list(walk: &Walk, node: &Node) -> bool {
    let place = |node: &Node| {
        let line = walk.line(node.start_byte());
        (
            line,
            node.start_byte() as usize - walk.text.line_to_byte(line),
        )
    };
    // Some grammars wrap a list once more.
    let mut node = node.clone();
    while let (1, Some(only)) = (node.child_count(), node.child(0)) {
        node = only;
    }
    let (first, column) = place(&node);
    // A heading and what is below it, and code in a text.
    if ["section", "table", "fenced"]
        .iter()
        .any(|k| node.kind().starts_with(k))
    {
        return false;
    }
    let mut last = None;
    let mut below = false;
    for child in node.children().filter(|child| !child.is_extra()) {
        let kind = child.kind();
        let own = NEXT_PART.iter().chain(&["where", "when", "case"]);
        let at = place(&child);
        below |= at.0 > first
            && at.1 == column
            && child.is_named()
            && !own.clone().any(|own| kind.starts_with(own))
            && !matches!(
                walk.text.byte(child.start_byte() as usize),
                b'{' | b'(' | b'['
            );
        last = Some(child);
    }
    // Something like `end` or `</p>` at the end makes it one thing.
    let ends = last.is_some_and(|last| {
        let kind = last.kind();
        let word = ["end", "clos", "ETag"].iter().any(|end| kind.contains(end));
        walk.line(last.start_byte()) > first && (!last.is_named() || word)
    });
    below && !ends
}

// ---------------------------------------------------------------- the indentation

/// How far in a line starts, `None` for a blank one.
fn indent(line: RopeSlice) -> Option<usize> {
    let mut indent = 0;
    for c in line.chars() {
        match c {
            ' ' => indent += 1,
            // As wide as it can be; files that mix them have no right answer.
            '\t' => indent += 8 - indent % 8,
            c if !c.is_whitespace() => return Some(indent),
            _ => {}
        }
    }
    None
}

/// Whether the next line that isn't blank is further in: that is where `from_indent` has a block.
fn goes_in(text: RopeSlice, line: usize) -> bool {
    // As in `block`, the last line can't be hidden.
    if line + 2 >= text.len_lines() {
        return false;
    }
    let mut below = text.lines_at(line + 1);
    indent(text.line(line))
        .is_some_and(|own| below.find_map(indent).is_some_and(|indent| indent > own))
}

fn from_indent(text: RopeSlice) -> Vec<Block> {
    let mut blocks = Vec::new();
    // First lines that may have more below them, each further in than the one before.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut last = 0;
    for (i, line) in text.lines().enumerate() {
        let Some(indent) = indent(line) else {
            continue;
        };
        let closing = closes(line);
        while let Some((first, column)) = open.pop_if(|(_, column)| *column >= indent) {
            // The bracket at the end goes with it.
            let ends_here = closing && last > first && column == indent;
            blocks.extend(block(text, first, if ends_here { i } else { last }));
        }
        open.push((i, indent));
        last = i;
    }
    for (first, _) in open {
        blocks.extend(block(text, first, last));
    }
    blocks.sort_by_key(|b| b.first);
    blocks
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;
    use helix_core::{syntax::Loader, Rope};

    fn blocks(language: &str, text: &str) -> Vec<(usize, usize)> {
        let text = Rope::from(text);
        let config = helix_loader::config::default_lang_config();
        let loader = Loader::new(config.try_into().unwrap()).unwrap();
        let syntax = loader.language_for_name(language).map(|language| {
            Syntax::new(text.slice(..), language, &loader).expect("the grammar is there")
        });
        let all = all(text.slice(..), syntax.as_ref());
        // From inside a block, the same ones are around it.
        for line in 0..text.len_lines() {
            let mut expected: Vec<_> = all
                .iter()
                .filter(|b| b.first <= line && line <= b.last)
                .copied()
                .collect();
            expected.reverse();
            let found = around(text.slice(..), syntax.as_ref(), line);
            assert_eq!(found, expected, "{language} line {line}");
        }
        // Looking at some of the lines finds the same as looking at all of them.
        let n = text.len_lines();
        for from in 0..n {
            for lines in [
                vec![from..n],
                vec![0..from, from + 1..n],
                vec![from..from + 1],
            ] {
                let lines: Vec<_> = lines.into_iter().filter(|l| !l.is_empty()).collect();
                let firsts = all.iter().map(|b| b.first);
                let expected: Vec<_> = firsts
                    .filter(|first| lines.iter().any(|lines| lines.contains(first)))
                    .collect();
                let found = starts(text.slice(..), syntax.as_ref(), &lines);
                assert_eq!(found, expected, "{language} lines {lines:?}");
            }
        }
        all.iter().map(|b| (b.first, b.last)).collect()
    }

    #[test]
    fn from_the_indentation() {
        let text = "a\n  b\n\n    c\n  d\n\ne {\n\tf\n}\ng\n  h\n)x\n";
        assert_eq!(blocks("", text), [(0, 4), (1, 3), (6, 8), (9, 10)]);
        assert_eq!(blocks("", ""), []);
        assert_eq!(blocks("", "a\n  b"), []);
        assert_eq!(blocks("", "a\n  b\n  c"), [(0, 1)]);
    }

    /// Every text of up to six of these pieces.
    #[test]
    fn the_next_line_tells_where_the_indentation_has_a_block() {
        let pieces = ["a", " ", "\n", "}", "\t"];
        for len in 0..=6 {
            for mut n in 0..pieces.len().pow(len) {
                let mut text = String::new();
                for _ in 0..len {
                    text += pieces[n % pieces.len()];
                    n /= pieces.len();
                }
                let rope = Rope::from(text.as_str());
                let rope = rope.slice(..);
                let expected: Vec<_> = from_indent(rope).iter().map(|b| b.first).collect();
                let found = starts(rope, None, &[0..rope.len_lines()]);
                assert_eq!(found, expected, "{text:?}");
            }
        }
    }

    #[test]
    fn rust() {
        let text = "\
use a::{
    b,
};

/// Doc
/// more
fn long(
    a: A,
) -> B
where
    A: C,
{
    if a {
        1
    } else if b {
        2
    } else {
        3
    };
    foo(|x| {
        y
    });
    let s = a
        .b()
        .c();
}
";
        let expected = [
            (0, 2),
            (6, 25),
            (9, 10),
            (11, 25),
            (12, 13),
            (14, 15),
            (16, 18),
            (19, 21),
            (22, 24),
        ];
        assert_eq!(blocks("rust", text), expected);
    }

    #[test]
    fn python() {
        let text = "\
class A:
    x = 1

    @dec
    def f(
        self,
    ):
        if a:
            b()
            c()
        # why
        elif d:
            e()
        else:
            g()

        try:
            h()
        except E:
            i()


z = {
    1: 2,
}
";
        let expected = [
            (0, 19),
            (4, 19),
            (7, 10),
            (11, 12),
            (13, 14),
            (16, 17),
            (18, 19),
            (22, 24),
        ];
        assert_eq!(blocks("python", text), expected);
    }

    #[test]
    fn other_languages() {
        let js = "if (a) {\n  b();\n} else {\n  c();\n}\ntry {\n  d(\n    1,\n  );\n} catch (e) {\n  f();\n}\n";
        assert_eq!(
            blocks("javascript", js),
            [(0, 1), (2, 4), (5, 8), (6, 8), (9, 11)]
        );
        let json = "{\n  \"a\": [\n    1\n  ],\n  \"b\": {}\n}\n";
        assert_eq!(blocks("json", json), [(0, 5), (1, 3)]);
        let yaml = "a:\n  b: 1\n  c:\n    - d\n    - e\nf: 2\n";
        assert_eq!(blocks("yaml", yaml), [(0, 4), (2, 4)]);
        let toml = "[a]\nb = 1\nc = 2\n\n[d]\ne = [\n  3,\n]\n";
        assert_eq!(blocks("toml", toml), [(0, 2), (4, 7), (5, 7)]);
        let html = "<div>\n  <p>\n  a\n  </p>\n</div>\n";
        assert_eq!(blocks("html", html), [(0, 4), (1, 3)]);
        let c = "int f(void)\n{\n  if (a)\n  {\n    b();\n  }\n  else\n  {\n    c();\n  }\n}\n";
        assert_eq!(
            blocks("c", c),
            [(0, 10), (1, 10), (2, 5), (3, 5), (6, 9), (7, 9)]
        );
        let go = "func f() {\n\tif a {\n\t\tb()\n\t} else {\n\t\tc()\n\t}\n}\n";
        assert_eq!(blocks("go", go), [(0, 6), (1, 2), (3, 5)]);
        let bash = "f() {\n  if a; then\n    b\n  else\n    c\n  fi\n}\n";
        assert_eq!(blocks("bash", bash), [(0, 6), (1, 2), (3, 4)]);
    }

    #[test]
    fn markdown_with_code_in_it() {
        let text = "\
# One

Text.

## Two

- a
  - b

```rust
fn a() {
    b();
}
```

# Three
";
        let found = blocks("markdown", text);
        for expected in [(0, 13), (4, 13), (9, 13), (10, 12)] {
            assert!(found.contains(&expected), "{expected:?} in {found:?}");
        }
    }
}
