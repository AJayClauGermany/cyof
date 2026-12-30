//! Per-language extraction: source text in, [`SourceFile`] out.

mod css;
mod html;
mod js;
mod python;
mod rust;

use crate::model::{Lang, RawRef, RawTarget, RefKind, SourceFile, Ty};
use std::collections::HashMap;
use tree_sitter::{Language, Node, Parser, Tree};

pub fn extract(path: &str, lang: Lang, src: &str) -> SourceFile {
    let mut file = SourceFile::new(path, lang, src.lines().count() as u32);
    match lang {
        Lang::Rust => rust::extract(src, &mut file),
        Lang::Python => python::extract(src, &mut file),
        Lang::JavaScript | Lang::TypeScript => js::extract(src, &mut file, 0),
        Lang::Html => html::extract(src, &mut file),
        Lang::Css => css::extract(src, &mut file, 0),
    }
    file
}

pub use js::bundler_inputs;

fn parse(language: Language, src: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&language).ok()?;
    parser.parse(src, None).filter(|t| !too_deep(t))
}

/// The walkers recurse, so nesting is bounded by the stack `scan` gives them.
/// Only generated code comes anywhere near this.
const MAX_NESTING: u32 = 10_000;

fn too_deep(tree: &Tree) -> bool {
    let mut cursor = tree.walk();
    loop {
        if cursor.depth() > MAX_NESTING {
            return true;
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return false;
            }
        }
    }
}

fn text<'a>(node: Node, src: &'a str) -> &'a str {
    src.get(node.byte_range()).unwrap_or("")
}

fn line(node: Node) -> u32 {
    node.start_position().row as u32 + 1
}

fn end_line(node: Node) -> u32 {
    let end = node.end_position();
    // Nodes that swallow their trailing newline end at column 0 of the next line.
    let row = if end.column == 0 && end.row > node.start_position().row { end.row - 1 } else { end.row };
    row as u32 + 1
}

fn kids<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn child_of_kind<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    kids(node).into_iter().find(|c| c.kind() == kind)
}

/// Source text with the common indentation of continuation lines removed.
fn dedent(s: &str) -> String {
    let s = s.trim_end();
    let indent =
        s.lines().skip(1).filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let mut out = String::with_capacity(s.len());
    for (i, l) in s.lines().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(if i == 0 { l } else { l.get(indent..).unwrap_or("") });
    }
    out
}

/// Declaration text from `start` up to (not including) byte `end`.
fn signature(src: &str, start: usize, end: usize) -> String {
    let raw = src.get(start..end).unwrap_or("").trim_end();
    dedent(raw.trim_end_matches([';', ',']))
}

/// Methods whose callback receives the elements (or content) of the receiver.
const CALLBACKS: &[&str] = &[
    "map",
    "filter",
    "for_each",
    "forEach",
    "any",
    "all",
    "every",
    "some",
    "find",
    "findLast",
    "findIndex",
    "position",
    "flat_map",
    "flatMap",
    "filter_map",
    "find_map",
    "map_while",
    "take_while",
    "skip_while",
    "retain",
    "inspect",
    "is_some_and",
    "is_none_or",
    "is_ok_and",
    "and_then",
    "map_or",
    "map_or_else",
    "partition",
    "sort_by_key",
    "max_by_key",
    "min_by_key",
    "sort_by_cached_key",
    "sort_by",
    "sort",
];

/// Methods from a collection to a collection of the same things.
pub const SAME_ELEMENTS: &[&str] = &[
    "iter",
    "iter_mut",
    "into_iter",
    "par_iter",
    "filter",
    "rev",
    "skip",
    "take",
    "take_while",
    "skip_while",
    "chain",
    "peekable",
    "cloned",
    "copied",
    "by_ref",
    "drain",
    "inspect",
    "as_slice",
    "to_vec",
    "slice",
    "concat",
    "reverse",
    "sort",
    "toSorted",
    "toReversed",
    "step_by",
    "values",
    "collect",
];

/// Methods from a collection to one of its elements.
pub const ONE_ELEMENT: &[&str] = &[
    "first",
    "last",
    "first_mut",
    "last_mut",
    "get",
    "get_mut",
    "next",
    "next_back",
    "pop",
    "nth",
    "find",
    "findLast",
    "peek",
    "at",
    "shift",
    "max_by_key",
    "min_by_key",
    "remove",
    "swap_remove",
    "pop_front",
    "pop_back",
];

/// Lexical scopes plus the references seen so far. Shared by every walker.
struct Walk<'s> {
    src: &'s str,
    scopes: Vec<HashMap<String, Ty>>,
    refs: Vec<RawRef>,
}

impl<'s> Walk<'s> {
    fn new(src: &'s str) -> Walk<'s> {
        Walk { src, scopes: vec![HashMap::new()], refs: vec![] }
    }

    fn push(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop(&mut self) {
        self.scopes.pop();
    }

    fn bind(&mut self, name: &str, ty: Ty) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), ty);
        }
    }

    fn local(&self, name: &str) -> Option<&Ty> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    fn add(&mut self, target: RawTarget, kind: RefKind, line: u32) {
        self.refs.push(RawRef { target, kind, line, tentative: false });
    }

    fn text(&self, node: Node) -> &'s str {
        text(node, self.src)
    }
}
