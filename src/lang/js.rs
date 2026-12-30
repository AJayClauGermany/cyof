use super::*;
use crate::model::*;

const WRAPPERS: &[&str] = &["Promise", "Partial", "Readonly", "Required", "NonNullable", "Awaited", "Ref", "RefObject"];

/// Extracts a script. `offset` shifts line numbers, for scripts inside HTML.
pub fn extract(src: &str, file: &mut SourceFile, offset: u32) {
    // JSX is only ambiguous with old-style casts, which `.tsx` forbids anyway.
    let ext = file.path.rsplit('.').next().unwrap_or("");
    let language = match ext {
        "ts" | "mts" | "cts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
        _ => tree_sitter_javascript::LANGUAGE.into(),
    };
    let Some(tree) = parse(language, src) else {
        file.has_errors = true;
        return;
    };
    let root = tree.root_node();
    file.has_errors |= root.has_error();
    if offset == 0 && file.lang != Lang::Html {
        file.doc = file_doc(root, src);
    }

    let first = (file.items.len(), file.imports.len(), file.refs.len());
    let mut cx = Cx { src, file, top: JsWalk::new(src) };
    cx.statements(root, None);
    let refs = std::mem::take(&mut cx.top.w.refs);
    file.refs.extend(refs);

    // `export { a }` and `export default a` make earlier declarations public.
    for e in file.exports.clone() {
        if let Export::Local { local, .. } = e {
            for i in file.items.iter_mut().filter(|i| i.parent.is_none() && i.name == local) {
                i.vis = Vis::Public;
            }
        }
    }
    if offset > 0 {
        for i in &mut file.items[first.0..] {
            i.line += offset;
            i.end_line += offset;
            i.refs.iter_mut().for_each(|r| r.line += offset);
        }
        for i in &mut file.imports[first.1..] {
            i.line += offset;
            i.end_line += offset;
        }
        file.refs[first.2..].iter_mut().for_each(|r| r.line += offset);
    }
}

/// Paths a bundler config gives as `input` or `entry`, including through
/// helpers such as `resolve(__dirname, "index.html")`.
pub fn bundler_inputs(src: &str) -> Vec<String> {
    fn strings(node: Node, src: &str, inside: bool, out: &mut Vec<String>) {
        if node.kind() == "pair" {
            let key = node.child_by_field_name("key").map_or("", |k| text(k, src).trim_matches(['"', '\'']));
            if let Some(v) = node.child_by_field_name("value") {
                strings(v, src, inside || matches!(key, "input" | "entry"), out);
            }
            return;
        }
        if inside && let Some(s) = string_value(node, src) {
            out.push(s);
        }
        kids(node).into_iter().for_each(|c| strings(c, src, inside, out));
    }
    let mut out = vec![];
    if let Some(tree) = parse(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), src) {
        strings(tree.root_node(), src, false, &mut out);
    }
    out
}

/// A leading `/** */` that is set apart from the first statement, or marked
/// `@file`/`@module`, documents the file.
fn file_doc(root: Node, src: &str) -> Option<String> {
    let all = kids(root);
    let first = all.iter().find(|c| c.kind() != "hash_bang_line")?;
    let t = text(*first, src);
    if first.kind() != "comment" || !t.starts_with("/**") {
        return None;
    }
    let marked = ["@file", "@module", "@packageDocumentation"].iter().any(|m| t.contains(m));
    let next = first.next_named_sibling();
    let apart =
        next.is_none_or(|n| line(n) > end_line(*first) + 1 || matches!(n.kind(), "import_statement" | "comment"));
    (marked || apart).then(|| jsdoc(t))
}

fn jsdoc(t: &str) -> String {
    let t = t.trim_start_matches("/**").trim_end_matches("*/");
    let lines: Vec<&str> = t
        .lines()
        .map(|l| {
            let l = l.trim();
            let l = l.strip_prefix('*').unwrap_or(l);
            l.strip_prefix(' ').unwrap_or(l)
        })
        .collect();
    lines.join("\n").trim().to_string()
}

fn string_value(node: Node, src: &str) -> Option<String> {
    match node.kind() {
        "string" => Some(child_of_kind(node, "string_fragment").map_or("", |f| text(f, src)).to_string()),
        "template_string" if child_of_kind(node, "template_substitution").is_none() => {
            Some(text(node, src).trim_matches('`').to_string())
        }
        _ => None,
    }
}

/// `require("x")` → `x`, also through `require("x").y`.
fn required(node: Node, src: &str) -> Option<String> {
    if node.kind() != "call_expression" || text(node.child_by_field_name("function")?, src) != "require" {
        return None;
    }
    string_value(*kids(node.child_by_field_name("arguments")?).first()?, src)
}

/// `a.b.c` → `[a, b, c]`, if it is nothing but names.
fn member_path(node: Node, src: &str) -> Option<Vec<String>> {
    match node.kind() {
        "identifier" | "type_identifier" | "shorthand_property_identifier" => Some(vec![text(node, src).to_string()]),
        "non_null_expression" | "parenthesized_expression" => member_path(*kids(node).first()?, src),
        "member_expression" => {
            let mut p = member_path(node.child_by_field_name("object")?, src)?;
            p.push(text(node.child_by_field_name("property")?, src).to_string());
            Some(p)
        }
        "nested_type_identifier" | "nested_identifier" => {
            Some(text(node, src).split('.').map(|s| s.trim().to_string()).collect())
        }
        _ => None,
    }
}

struct Cx<'s, 'f> {
    src: &'s str,
    file: &'f mut SourceFile,
    top: JsWalk<'s>,
}

impl<'s> Cx<'s, '_> {
    fn statements(&mut self, body: Node, parent: Option<usize>) {
        let mut doc: Option<(Node, String)> = None;
        for node in kids(body) {
            if node.kind() == "comment" {
                let t = text(node, self.src);
                doc = t.starts_with("/**").then(|| (node, jsdoc(t)));
                continue;
            }
            let d = doc.take().filter(|(c, _)| line(node) <= end_line(*c) + 1);
            let start = d.as_ref().map(|(c, _)| line(*c));
            self.statement(node, node, parent, d.map(|d| d.1), start, false);
        }
    }

    fn statement(
        &mut self,
        node: Node,
        outer: Node,
        parent: Option<usize>,
        doc: Option<String>,
        start: Option<u32>,
        exported: bool,
    ) {
        let src = self.src;
        let vis = if exported { Vis::Public } else { Vis::Private };
        let base = |name: &str, kind| {
            let mut i = Item::new(name, kind, vis, start.unwrap_or(line(outer)), end_line(outer));
            i.parent = parent;
            i.doc = doc.clone();
            i
        };
        let name = || node.child_by_field_name("name").map_or("default", |n| text(n, src));
        let sig = |end: usize| signature(src, outer.start_byte(), end);
        match node.kind() {
            "import_statement" => self.import(node, parent),
            "export_statement" => self.export(node, parent, doc, start),
            "ambient_declaration" => {
                for c in kids(node) {
                    self.statement(c, outer, parent, doc.clone(), start, exported);
                }
            }
            "function_declaration"
            | "generator_function_declaration"
            | "function_signature"
            | "function_expression"
            | "generator_function" => {
                // Overloads and their implementation are one function.
                if let Some(prev) = self.file.items.last_mut()
                    && prev.name == name()
                    && prev.kind == Kind::Function
                    && prev.parent == parent
                    && prev.end_line + 1 >= line(outer)
                    && prev.refs.is_empty()
                {
                    let mut w = JsWalk::new(src);
                    w.function(node);
                    prev.refs = w.w.refs;
                    prev.end_line = end_line(outer);
                    return;
                }
                let end = node.child_by_field_name("body").map_or(node.end_byte(), |b| b.start_byte());
                let mut item = base(name(), Kind::Function);
                item.signature = sig(end);
                let mut w = JsWalk::new(src);
                w.function(node);
                item.ty = w.return_ty(node);
                item.refs = w.w.refs;
                self.file.items.push(item);
            }
            "class_declaration" | "abstract_class_declaration" | "class" => {
                let item = base(name(), Kind::Class);
                self.class(node, outer, item);
            }
            "interface_declaration" => {
                let mut item = base(name(), Kind::Interface);
                item.signature = sig(node.end_byte());
                let mut w = JsWalk::new(src);
                w.type_params(node);
                if let Some(e) = child_of_kind(node, "extends_type_clause") {
                    item.bases = kids(e).into_iter().filter_map(|t| w.ty_path(t)).collect();
                }
                if let Some(b) = node.child_by_field_name("body") {
                    item.fields = w.type_fields(b);
                }
                w.children(node, &["name"]);
                item.refs = w.w.refs;
                self.file.items.push(item);
            }
            "type_alias_declaration" => {
                let mut item = base(name(), Kind::Type);
                item.signature = sig(node.end_byte());
                let mut w = JsWalk::new(src);
                w.type_params(node);
                if let Some(v) = node.child_by_field_name("value") {
                    item.ty = w.ty(v);
                    if v.kind() == "object_type" {
                        item.fields = w.type_fields(v);
                    }
                    w.visit(v);
                }
                item.refs = w.w.refs;
                self.file.items.push(item);
            }
            "enum_declaration" => {
                let mut item = base(name(), Kind::Enum);
                item.signature = sig(node.end_byte());
                self.file.items.push(item);
            }
            "internal_module" | "module" => {
                let mut item = base(name().trim_matches(['"', '\'']), Kind::Module);
                let b = node.child_by_field_name("body");
                item.signature = sig(b.map_or(node.end_byte(), |b| b.start_byte()));
                self.file.items.push(item);
                let index = self.file.items.len() - 1;
                if let Some(b) = b {
                    self.statements(b, Some(index));
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                self.variables(node, outer, parent, doc, start, vis);
            }
            "expression_statement" => {
                let Some(e) = kids(node).first().copied() else { return };
                if e.kind() == "internal_module" {
                    return self.statement(e, outer, parent, doc, start, exported);
                }
                if e.kind() == "assignment_expression" && self.commonjs(e, node, doc, start) {
                    return;
                }
                self.code(node, parent);
            }
            "empty_statement" => {}
            _ => self.code(node, parent),
        }
    }

    fn code(&mut self, node: Node, parent: Option<usize>) {
        self.top.visit(node);
        if let Some(p) = parent {
            let refs = std::mem::take(&mut self.top.w.refs);
            self.file.items[p].refs.extend(refs);
        }
    }

    fn import(&mut self, node: Node, parent: Option<usize>) {
        let src = self.src;
        let spec = node.child_by_field_name("source").and_then(|s| string_value(s, src));
        let mut bindings = vec![];
        if let Some(clause) = child_of_kind(node, "import_clause") {
            let spec = spec.clone().unwrap_or_default();
            let mut add = |local: &str, name: &str| {
                bindings.push(Binding { local: local.into(), path: vec![spec.clone(), name.into()] })
            };
            for c in kids(clause) {
                match c.kind() {
                    "identifier" => add(text(c, src), "default"),
                    "namespace_import" => add(kids(c).first().map_or("", |n| text(*n, src)), "*"),
                    "named_imports" => {
                        for s in kids(c).into_iter().filter(|s| s.kind() == "import_specifier") {
                            let name = s.child_by_field_name("name").map_or("", |n| text(n, src));
                            let local = s.child_by_field_name("alias").map_or(name, |n| text(n, src));
                            add(local, name.trim_matches(['"', '\'']));
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(req) = child_of_kind(node, "import_require_clause") {
            // `import x = require("y")`
            let local = kids(req).first().map_or("", |n| text(*n, src));
            let spec = req.child_by_field_name("source").and_then(|s| string_value(s, src)).unwrap_or_default();
            bindings.push(Binding { local: local.into(), path: vec![spec, "*".into()] });
        }
        if bindings.is_empty() {
            bindings.push(Binding { local: String::new(), path: vec![spec.unwrap_or_default(), String::new()] });
        }
        self.push_import(node, Vis::Private, bindings, parent);
    }

    fn push_import(&mut self, node: Node, vis: Vis, bindings: Vec<Binding>, parent: Option<usize>) {
        self.file.imports.push(Import {
            line: line(node),
            end_line: end_line(node),
            text: signature(self.src, node.start_byte(), node.end_byte()),
            vis,
            bindings,
            parent,
        });
    }

    fn export(&mut self, node: Node, parent: Option<usize>, doc: Option<String>, start: Option<u32>) {
        let src = self.src;
        let top = parent.is_none();
        let spec = node.child_by_field_name("source").and_then(|s| string_value(s, src));
        let clause = child_of_kind(node, "export_clause");
        if let Some(spec) = spec {
            let mut bindings = vec![];
            if let Some(clause) = clause {
                for s in kids(clause).into_iter().filter(|s| s.kind() == "export_specifier") {
                    let source = s.child_by_field_name("name").map_or("", |n| text(n, src)).to_string();
                    let name = s.child_by_field_name("alias").map_or(source.clone(), |n| text(n, src).into());
                    // Bound to nothing locally: a re-export does not enter scope.
                    bindings.push(Binding { local: String::new(), path: vec![spec.clone(), source.clone()] });
                    self.file.exports.push(Export::From { name, spec: spec.clone(), source });
                }
            } else {
                bindings.push(Binding { local: String::new(), path: vec![spec.clone(), "*".into()] });
                match child_of_kind(node, "namespace_export").and_then(|n| kids(n).first().copied()) {
                    Some(n) => {
                        let name = text(n, src).to_string();
                        self.file.exports.push(Export::From { name, spec, source: "*".into() });
                    }
                    None => self.file.exports.push(Export::Star { spec }),
                }
            }
            self.push_import(node, Vis::Public, bindings, parent);
            return;
        }
        if let Some(clause) = clause {
            for s in kids(clause).into_iter().filter(|s| s.kind() == "export_specifier") {
                let local = s.child_by_field_name("name").map_or("", |n| text(n, src)).to_string();
                let name = s.child_by_field_name("alias").map_or(local.clone(), |n| text(n, src).into());
                self.file.exports.push(Export::Local { name, local });
            }
            return;
        }
        let default = {
            let mut c = node.walk();
            node.children(&mut c).any(|c| c.kind() == "default")
        };
        let before = self.file.items.len();
        if let Some(d) = node.child_by_field_name("declaration") {
            self.statement(d, node, parent, doc, start, true);
        } else if let Some(v) = node
            .child_by_field_name("value")
            .or_else(|| kids(node).into_iter().find(|c| !matches!(c.kind(), "decorator" | "comment")))
        {
            match v.kind() {
                "identifier" => {
                    let local = text(v, src).to_string();
                    self.file.exports.push(Export::Local { name: "default".into(), local });
                    return;
                }
                "function_expression" | "generator_function" | "class" => {
                    self.statement(v, node, parent, doc, start, true)
                }
                _ => {
                    let mut item =
                        Item::new("default", Kind::Variable, Vis::Public, start.unwrap_or(line(node)), end_line(node));
                    item.doc = doc;
                    item.parent = parent;
                    self.value(&mut item, v, node, None);
                    self.file.items.push(item);
                }
            }
        }
        if top {
            for i in before..self.file.items.len() {
                if self.file.items[i].parent.is_none() {
                    let local = self.file.items[i].name.clone();
                    let name = if default { "default".into() } else { local.clone() };
                    self.file.exports.push(Export::Local { name, local });
                }
            }
        }
    }

    /// Fills in an item from the expression assigned to it.
    fn value(&mut self, item: &mut Item, value: Node, outer: Node, ty: Option<Node>) {
        let src = self.src;
        let mut w = JsWalk::new(src);
        let mut v = value;
        // `memo(function X() {})`, `forwardRef((p) => ..)`: still a function.
        if v.kind() == "call_expression"
            && let Some(first) = v.child_by_field_name("arguments").and_then(|a| kids(a).first().copied())
            && matches!(first.kind(), "arrow_function" | "function_expression")
        {
            v = first;
        }
        let start = outer.start_byte();
        match v.kind() {
            "arrow_function" | "function_expression" | "generator_function" => {
                item.kind = Kind::Function;
                let end = v.child_by_field_name("body").map_or(v.end_byte(), |b| b.start_byte());
                item.signature = signature(src, start, end);
                if let Some(t) = ty {
                    w.visit(t);
                }
                item.ty = w.return_ty(v);
                w.visit(value);
            }
            _ => {
                if let Some(t) = ty {
                    item.ty = w.ty(t);
                    w.visit(t);
                } else {
                    item.ty = w.expr_ty(value);
                }
                let full = signature(src, start, outer.end_byte());
                let short =
                    signature(src, start, value.start_byte()).trim_end().trim_end_matches('=').trim_end().to_string();
                item.signature = if full.len() <= 100 && !full.contains('\n') { full } else { short + " = …" };
                w.visit(value);
            }
        }
        item.refs = w.w.refs;
    }

    fn variables(
        &mut self,
        node: Node,
        outer: Node,
        parent: Option<usize>,
        doc: Option<String>,
        start: Option<u32>,
        vis: Vis,
    ) {
        let src = self.src;
        let decls: Vec<Node> = kids(node).into_iter().filter(|c| c.kind() == "variable_declarator").collect();
        let single = decls.len() == 1;
        for d in decls {
            let Some(name) = d.child_by_field_name("name") else { continue };
            let value = d.child_by_field_name("value");
            let ty = child_of_kind(d, "type_annotation");
            if let Some(v) = value {
                let (inner, picked) = match v.kind() {
                    "member_expression" => (v.child_by_field_name("object"), v.child_by_field_name("property")),
                    _ => (Some(v), None),
                };
                if let Some(spec) = inner.and_then(|i| required(i, src)) {
                    let bindings = match (name.kind(), picked) {
                        ("identifier", p) => vec![Binding {
                            local: text(name, src).into(),
                            path: vec![spec, p.map_or("*", |p| text(p, src)).into()],
                        }],
                        _ => kids(name)
                            .into_iter()
                            .filter_map(|c| {
                                let (key, local) = match c.kind() {
                                    "shorthand_property_identifier_pattern" => (c, c),
                                    "pair_pattern" => (c.child_by_field_name("key")?, c.child_by_field_name("value")?),
                                    _ => return None,
                                };
                                Some(Binding {
                                    local: text(local, src).into(),
                                    path: vec![spec.clone(), text(key, src).into()],
                                })
                            })
                            .collect(),
                    };
                    self.push_import(outer, vis, bindings, parent);
                    continue;
                }
            }
            let (from, to) = if single { (outer, end_line(outer)) } else { (d, end_line(d)) };
            let is_const = text(node, src).starts_with("const");
            let kind = if is_const { Kind::Constant } else { Kind::Variable };
            let begin = if single { start.unwrap_or(line(outer)) } else { line(d) };
            if name.kind() == "identifier" {
                let mut item = Item::new(text(name, src), kind, vis, begin, to);
                item.parent = parent;
                item.doc = doc.clone();
                match value {
                    Some(v) if v.kind() == "class" => {
                        item.kind = Kind::Class;
                        self.class(v, from, item);
                        continue;
                    }
                    Some(v) => self.value(&mut item, v, from, ty),
                    None => {
                        item.signature = signature(src, from.start_byte(), from.end_byte());
                        let mut w = JsWalk::new(src);
                        if let Some(t) = ty {
                            item.ty = w.ty(t);
                            w.visit(t);
                        }
                        item.refs = w.w.refs;
                    }
                }
                self.file.items.push(item);
            } else {
                // `export const { a, b } = make()`: one item per name.
                let mut names = vec![];
                pattern_names(name, src, &mut names);
                for n in names {
                    let mut item = Item::new(n, kind, vis, begin, to);
                    item.parent = parent;
                    item.doc = doc.clone();
                    if let Some(v) = value {
                        self.value(&mut item, v, from, None);
                        item.ty = Ty::Unknown;
                        item.kind = kind;
                    }
                    self.file.items.push(item);
                }
            }
        }
    }

    /// `module.exports = ..`, `exports.x = ..`.
    fn commonjs(&mut self, e: Node, stmt: Node, doc: Option<String>, start: Option<u32>) -> bool {
        let src = self.src;
        let (Some(l), Some(r)) = (e.child_by_field_name("left"), e.child_by_field_name("right")) else { return false };
        let Some(p) = member_path(l, src) else { return false };
        let p: Vec<&str> = p.iter().map(String::as_str).collect();
        let name = match p[..] {
            ["module", "exports"] | ["exports"] => None,
            ["module", "exports", n] | ["exports", n] => Some(n.to_string()),
            _ => return false,
        };
        let exports = &mut self.file.exports;
        match (name, r.kind()) {
            (None, "object") => {
                for c in kids(r) {
                    let (key, value) = match c.kind() {
                        "shorthand_property_identifier" => (c, c),
                        "pair" => match (c.child_by_field_name("key"), c.child_by_field_name("value")) {
                            (Some(k), Some(v)) => (k, v),
                            _ => continue,
                        },
                        _ => continue,
                    };
                    if matches!(value.kind(), "identifier" | "shorthand_property_identifier") {
                        exports.push(Export::Local { name: text(key, src).into(), local: text(value, src).into() });
                    }
                }
                self.top.visit(r);
            }
            (name, "identifier") => {
                exports.push(Export::Local { name: name.unwrap_or("default".into()), local: text(r, src).into() });
            }
            (name, _) => {
                let name = name.unwrap_or("default".into());
                exports.push(Export::Local { name: name.clone(), local: name.clone() });
                let mut item =
                    Item::new(name, Kind::Variable, Vis::Public, start.unwrap_or(line(stmt)), end_line(stmt));
                item.doc = doc;
                self.value(&mut item, r, stmt, None);
                self.file.items.push(item);
            }
        }
        true
    }

    fn class(&mut self, node: Node, outer: Node, mut item: Item) {
        let src = self.src;
        let body = node.child_by_field_name("body");
        item.signature = signature(src, outer.start_byte(), body.map_or(node.end_byte(), |b| b.start_byte()));
        let mut w = JsWalk::new(src);
        w.type_params(node);
        if let Some(h) = child_of_kind(node, "class_heritage") {
            for c in kids(h) {
                match c.kind() {
                    // JavaScript's grammar puts the expression straight here.
                    "extends_clause" => {
                        item.bases.extend(c.child_by_field_name("value").and_then(|v| member_path(v, src)))
                    }
                    "implements_clause" => item.bases.extend(kids(c).into_iter().filter_map(|t| w.ty_path(t))),
                    _ => item.bases.extend(member_path(c, src)),
                }
            }
            w.visit(h);
        }
        for d in kids(node).into_iter().chain(kids(outer)).filter(|c| c.kind() == "decorator") {
            w.visit(d);
        }
        let parent = item.parent;
        let class_vis = item.vis;
        self.file.items.push(item);
        let index = self.file.items.len() - 1;
        let mut fields: Vec<(String, Ty)> = vec![];
        let mut doc: Option<(Node, String)> = None;
        for m in body.map(kids).unwrap_or_default() {
            if m.kind() == "comment" {
                let t = text(m, src);
                doc = t.starts_with("/**").then(|| (m, jsdoc(t)));
                continue;
            }
            let d = doc.take();
            let Some(name) = m.child_by_field_name("name").or_else(|| m.child_by_field_name("property")) else {
                w.visit(m);
                continue;
            };
            let name = text(name, src).to_string();
            let modifier = child_of_kind(m, "accessibility_modifier").map_or("", |a| text(a, src));
            let vis = match modifier {
                "private" => Vis::Private,
                "protected" => Vis::Restricted,
                _ if name.starts_with('#') => Vis::Private,
                _ => class_vis,
            };
            let mut child = Item::new(&name, Kind::Method, vis, d.as_ref().map_or(line(m), |d| line(d.0)), end_line(m));
            child.parent = Some(index);
            child.doc = d.map(|d| d.1);
            let value = m.child_by_field_name("value");
            let is_fn = value.is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression"));
            match m.kind() {
                "method_definition" | "method_signature" | "abstract_method_signature" => {
                    let end = m.child_by_field_name("body").map_or(m.end_byte(), |b| b.start_byte());
                    child.signature = signature(src, m.start_byte(), end);
                    let mut mw = JsWalk::new(src);
                    mw.function(m);
                    child.ty = mw.return_ty(m);
                    child.refs = mw.w.refs;
                    fields.extend(mw.fields);
                    let same = self
                        .file
                        .items
                        .last()
                        .is_some_and(|p| p.parent == Some(index) && p.name == name && p.refs.is_empty());
                    if same && m.kind() == "method_definition" {
                        let prev = self.file.items.last_mut().unwrap();
                        prev.refs = child.refs;
                        prev.end_line = child.end_line;
                    } else {
                        self.file.items.push(child);
                    }
                }
                _ if is_fn => {
                    let v = value.unwrap();
                    let end = v.child_by_field_name("body").map_or(v.end_byte(), |b| b.start_byte());
                    child.signature = signature(src, m.start_byte(), end);
                    let mut mw = JsWalk::new(src);
                    mw.visit(v);
                    child.ty = mw.return_ty(v);
                    child.refs = mw.w.refs;
                    self.file.items.push(child);
                }
                _ => {
                    // Plain fields inform typing and belong to the class.
                    let ty = match (child_of_kind(m, "type_annotation"), value) {
                        (Some(t), _) => w.ty(t),
                        (_, Some(v)) => w.expr_ty(v),
                        _ => Ty::Unknown,
                    };
                    fields.push((name, ty));
                    w.children(m, &["name", "property"]);
                }
            }
        }
        let item = &mut self.file.items[index];
        item.refs = w.w.refs;
        item.fields = fields;
        debug_assert_eq!(item.parent, parent);
    }
}

fn pattern_names(node: Node, src: &str, out: &mut Vec<String>) {
    match node.kind() {
        "identifier" | "shorthand_property_identifier_pattern" => out.push(text(node, src).to_string()),
        "object_assignment_pattern" | "assignment_pattern" => {
            if let Some(l) = node.child_by_field_name("left") {
                pattern_names(l, src, out);
            }
        }
        "pair_pattern" => {
            if let Some(v) = node.child_by_field_name("value") {
                pattern_names(v, src, out);
            }
        }
        _ => kids(node).into_iter().for_each(|c| pattern_names(c, src, out)),
    }
}

struct JsWalk<'s> {
    w: Walk<'s>,
    /// `this.x = ..` and constructor parameter properties.
    fields: Vec<(String, Ty)>,
    /// What the callback about to be visited will be called with.
    passed: Option<Ty>,
}

impl<'s> JsWalk<'s> {
    fn new(src: &'s str) -> JsWalk<'s> {
        JsWalk { w: Walk::new(src), fields: vec![], passed: None }
    }

    fn type_params(&mut self, node: Node) {
        for p in node.child_by_field_name("type_parameters").map(kids).unwrap_or_default() {
            if let Some(n) = p.child_by_field_name("name") {
                let bound = p.child_by_field_name("constraint");
                let ty = bound.and_then(|c| kids(c).first().map(|t| self.ty(*t))).unwrap_or(Ty::External);
                self.w.bind(self.w.text(n), ty);
                if let Some(b) = bound {
                    self.visit(b);
                }
            }
        }
    }

    fn type_fields(&self, body: Node) -> Vec<(String, Ty)> {
        kids(body)
            .into_iter()
            .filter(|m| m.kind() == "property_signature")
            .filter_map(|m| {
                let t = m.child_by_field_name("type")?;
                Some((self.w.text(m.child_by_field_name("name")?).to_string(), self.ty(t)))
            })
            .collect()
    }

    fn ty_path(&self, node: Node) -> Option<Vec<String>> {
        match self.ty(node) {
            Ty::Path(p) => Some(p),
            _ => None,
        }
    }

    fn ty(&self, node: Node) -> Ty {
        match node.kind() {
            "type_annotation" | "parenthesized_type" | "readonly_type" => {
                kids(node).first().map_or(Ty::Unknown, |t| self.ty(*t))
            }
            "type_identifier" | "identifier" => match self.w.local(self.w.text(node)) {
                Some(t) => t.clone(),
                None => Ty::Path(vec![self.w.text(node).to_string()]),
            },
            "nested_type_identifier" => member_path(node, self.w.src).map_or(Ty::Unknown, Ty::Path),
            "generic_type" => {
                let Some(name) = node.child_by_field_name("name") else { return Ty::Unknown };
                if WRAPPERS.contains(&self.w.text(name)) {
                    let args = node.child_by_field_name("type_arguments").map(kids).unwrap_or_default();
                    return args.first().map_or(Ty::Unknown, |a| self.ty(*a));
                }
                if matches!(self.w.text(name), "Array" | "ReadonlyArray" | "Set" | "Iterable") {
                    let args = node.child_by_field_name("type_arguments").map(kids).unwrap_or_default();
                    return Ty::List(Box::new(args.first().map_or(Ty::Unknown, |a| self.ty(*a))));
                }
                self.ty(name)
            }
            // `Foo | null | undefined`
            "union_type" => {
                let mut found = Ty::External;
                for c in kids(node) {
                    match self.ty(c) {
                        Ty::External => {}
                        t if found == Ty::External => found = t,
                        _ => return Ty::Unknown,
                    }
                }
                found
            }
            "this_type" => Ty::SelfTy,
            "array_type" => Ty::List(Box::new(kids(node).first().map_or(Ty::Unknown, |t| self.ty(*t)))),
            "predefined_type" | "literal_type" | "tuple_type" | "function_type" | "template_literal_type" => {
                Ty::External
            }
            _ => Ty::Unknown,
        }
    }

    fn return_ty(&self, node: Node) -> Ty {
        node.child_by_field_name("return_type").map_or(Ty::Unknown, |t| self.ty(t))
    }

    fn expr_ty(&self, node: Node) -> Ty {
        let child = |f: &str| node.child_by_field_name(f);
        match node.kind() {
            "this" | "super" => Ty::SelfTy,
            "identifier" => match self.w.local(self.w.text(node)) {
                Some(t) => t.clone(),
                None => Ty::Path(vec![self.w.text(node).to_string()]),
            },
            "member_expression" => match (child("object"), child("property")) {
                (Some(o), Some(p)) => match member_path(node, self.w.src) {
                    Some(path) if self.w.local(&path[0]).is_none() => Ty::Path(path),
                    _ => Ty::Field(Box::new(self.expr_ty(o)), self.w.text(p).to_string()),
                },
                _ => Ty::Unknown,
            },
            "new_expression" => match child("constructor").and_then(|c| member_path(c, self.w.src)) {
                Some(p) if self.w.local(&p[0]).is_none() => Ty::Path(p),
                _ => Ty::Unknown,
            },
            "call_expression" => {
                let Some(f) = child("function") else { return Ty::Unknown };
                if let Some(p) = member_path(f, self.w.src)
                    && self.w.local(&p[0]).is_none()
                {
                    return Ty::Call(p);
                }
                match (f.child_by_field_name("object"), f.child_by_field_name("property")) {
                    (Some(o), Some(p)) => Ty::MethodCall(Box::new(self.expr_ty(o)), self.w.text(p).to_string()),
                    _ => Ty::Unknown,
                }
            }
            "await_expression" | "parenthesized_expression" | "non_null_expression" | "satisfies_expression" => {
                kids(node).first().map_or(Ty::Unknown, |c| self.expr_ty(*c))
            }
            "subscript_expression" => child("object").map_or(Ty::Unknown, |o| Ty::Elem(Box::new(self.expr_ty(o)))),
            "as_expression" => kids(node).get(1).map_or(Ty::Unknown, |t| self.ty(*t)),
            "string"
            | "template_string"
            | "number"
            | "regex"
            | "true"
            | "false"
            | "null"
            | "undefined"
            | "array"
            | "arrow_function"
            | "function_expression" => Ty::External,
            _ => Ty::Unknown,
        }
    }

    fn pattern(&mut self, node: Node, ty: Ty) {
        match node.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => self.w.bind(self.w.text(node), ty),
            "object_assignment_pattern" | "assignment_pattern" => {
                if let Some(r) = node.child_by_field_name("right") {
                    self.visit(r);
                }
                if let Some(l) = node.child_by_field_name("left") {
                    self.pattern(l, ty);
                }
            }
            "object_pattern" => {
                for c in kids(node) {
                    let field = |n: &str| match ty {
                        Ty::Unknown | Ty::External => Ty::Unknown,
                        _ => Ty::Field(Box::new(ty.clone()), n.to_string()),
                    };
                    match c.kind() {
                        "shorthand_property_identifier_pattern" => {
                            let n = self.w.text(c);
                            self.w.bind(n, field(n));
                        }
                        "object_assignment_pattern" => {
                            let key = c.child_by_field_name("left").map_or("", |l| self.w.text(l));
                            self.pattern(c, field(key));
                        }
                        "pair_pattern" => {
                            let key = c.child_by_field_name("key").map_or("", |k| self.w.text(k));
                            if let Some(v) = c.child_by_field_name("value") {
                                self.pattern(v, field(key));
                            }
                        }
                        _ => self.pattern(c, Ty::Unknown),
                    }
                }
            }
            "comment" => {}
            _ => {
                for c in kids(node) {
                    self.pattern(c, Ty::Unknown);
                }
            }
        }
    }

    fn function(&mut self, node: Node) {
        let gets = self.passed.take().unwrap_or(Ty::Unknown);
        self.type_params(node);
        if let Some(p) = node.child_by_field_name("parameter") {
            self.pattern(p, gets.clone());
        }
        let mut gets = Some(gets);
        for p in node.child_by_field_name("parameters").map(kids).unwrap_or_default() {
            match p.kind() {
                "required_parameter" | "optional_parameter" => {
                    let t = p.child_by_field_name("type");
                    if let Some(t) = t {
                        self.visit(t);
                    }
                    let first = gets.take().unwrap_or(Ty::Unknown);
                    let ty = t.map_or(first, |t| self.ty(t));
                    if let Some(v) = p.child_by_field_name("value") {
                        self.visit(v);
                    }
                    if let Some(pat) = p.child_by_field_name("pattern") {
                        let promoted = child_of_kind(p, "accessibility_modifier").is_some()
                            || self.w.text(p).starts_with("readonly ");
                        if promoted {
                            self.fields.push((self.w.text(pat).to_string(), ty.clone()));
                        }
                        self.pattern(pat, ty);
                    }
                    for d in kids(p).into_iter().filter(|c| c.kind() == "decorator") {
                        self.visit(d);
                    }
                }
                "comment" => {}
                _ => {
                    let first = gets.take().unwrap_or(Ty::Unknown);
                    self.pattern(p, first);
                }
            }
        }
        if let Some(r) = node.child_by_field_name("return_type") {
            self.visit(r);
        }
        if let Some(b) = node.child_by_field_name("body") {
            self.visit(b);
        }
    }

    /// Names declared directly in a block are visible throughout it.
    fn hoist(&mut self, block: Node) {
        for c in kids(block) {
            match c.kind() {
                "function_declaration" | "class_declaration" | "generator_function_declaration" => {
                    if let Some(n) = c.child_by_field_name("name") {
                        self.w.bind(self.w.text(n), Ty::Unknown);
                    }
                }
                "lexical_declaration" | "variable_declaration" => {
                    let mut names = vec![];
                    for d in kids(c) {
                        if let Some(n) = d.child_by_field_name("name") {
                            pattern_names(n, self.w.src, &mut names);
                        }
                    }
                    names.iter().for_each(|n| self.w.bind(n, Ty::Unknown));
                }
                _ => {}
            }
        }
    }

    fn children(&mut self, node: Node, skip: &[&str]) {
        let skipped: Vec<Node> = skip.iter().filter_map(|f| node.child_by_field_name(f)).collect();
        for c in kids(node) {
            if !skipped.contains(&c) {
                self.visit(c);
            }
        }
    }

    fn names(&mut self, node: Node, kind: RefKind) {
        let at = line(node);
        if let Some(p) = member_path(node, self.w.src) {
            if self.w.local(&p[0]).is_none() {
                self.w.add(RawTarget::Path(p), kind, at);
                return;
            }
            if p.len() == 1 {
                return;
            }
        }
        if let (Some(o), Some(m)) = (node.child_by_field_name("object"), node.child_by_field_name("property")) {
            self.visit(o);
            if o.kind() != "super" || kind == RefKind::Call {
                let recv = self.expr_ty(o);
                // A bare property read says little unless we know the owner.
                if kind == RefKind::Call || !matches!(recv, Ty::Unknown | Ty::External) {
                    self.w.add(RawTarget::Member(recv, self.w.text(m).to_string()), kind, line(m));
                }
            }
        }
    }

    fn visit(&mut self, node: Node) {
        let child = |f: &str| node.child_by_field_name(f);
        match node.kind() {
            "comment" | "property_identifier" | "statement_identifier" | "string" => {}
            "statement_block" | "class_body" => {
                self.w.push();
                self.hoist(node);
                for c in kids(node) {
                    self.visit(c);
                }
                self.w.pop();
            }
            "arrow_function"
            | "function_expression"
            | "function_declaration"
            | "generator_function"
            | "generator_function_declaration"
            | "method_definition" => {
                self.w.push();
                self.function(node);
                self.w.pop();
            }
            "class" | "class_declaration" => {
                self.w.push();
                self.type_params(node);
                self.children(node, &["name", "type_parameters"]);
                self.w.pop();
            }
            "public_field_definition" | "field_definition" => self.children(node, &["name", "property"]),
            "variable_declarator" => {
                let t = child("type");
                if let Some(t) = t {
                    self.visit(t);
                }
                if let Some(v) = child("value") {
                    self.visit(v);
                    if let Some(spec) = required(v, self.w.src) {
                        self.w.add(RawTarget::File(spec), RefKind::Value, line(v));
                    }
                }
                let ty = match (t, child("value")) {
                    (Some(t), _) => self.ty(t),
                    (_, Some(v)) => self.expr_ty(v),
                    _ => Ty::Unknown,
                };
                if let Some(n) = child("name") {
                    self.pattern(n, ty);
                }
            }
            "for_statement" => {
                self.w.push();
                self.children(node, &[]);
                self.w.pop();
            }
            "for_in_statement" => {
                if let Some(r) = child("right") {
                    self.visit(r);
                }
                self.w.push();
                if let Some(l) = child("left") {
                    // `in` yields keys, `of` yields elements.
                    let of = child("operator").is_some_and(|o| self.w.text(o) == "of");
                    let over = child("right").filter(|_| of).map(|r| Ty::Elem(Box::new(self.expr_ty(r))));
                    self.pattern(l, over.unwrap_or(Ty::Unknown));
                }
                if let Some(b) = child("body") {
                    self.visit(b);
                }
                self.w.pop();
            }
            "catch_clause" => {
                self.w.push();
                if let Some(p) = child("parameter") {
                    self.pattern(p, Ty::Unknown);
                }
                if let Some(b) = child("body") {
                    self.visit(b);
                }
                self.w.pop();
            }
            "call_expression" => {
                let Some(f) = child("function") else { return };
                let args = child("arguments");
                let first = args.and_then(|a| kids(a).first().copied());
                if (f.kind() == "import" || self.w.text(f) == "require")
                    && let Some(spec) = first.and_then(|a| string_value(a, self.w.src))
                {
                    self.w.add(RawTarget::File(spec), RefKind::Value, line(node));
                    return;
                }
                match f.kind() {
                    "identifier" | "member_expression" => self.names(f, RefKind::Call),
                    _ => self.visit(f),
                }
                if let Some(t) = child("type_arguments") {
                    self.visit(t);
                }
                let recv = f
                    .child_by_field_name("object")
                    .filter(|_| f.child_by_field_name("property").is_some_and(|p| CALLBACKS.contains(&self.w.text(p))));
                let gives = recv.map(|r| Ty::Inner(Box::new(self.expr_ty(r))));
                for a in args.map(kids).unwrap_or_default() {
                    self.passed =
                        gives.clone().filter(|_| matches!(a.kind(), "arrow_function" | "function_expression"));
                    self.visit(a);
                }
            }
            "new_expression" => {
                let args = child("arguments").map(kids).unwrap_or_default();
                let ctor = child("constructor");
                if ctor.is_some_and(|c| self.w.text(c) == "URL")
                    && args.get(1).is_some_and(|a| self.w.text(*a) == "import.meta.url")
                    && let Some(spec) = args.first().and_then(|a| string_value(*a, self.w.src))
                {
                    self.w.add(RawTarget::File(spec), RefKind::Value, line(node));
                    return;
                }
                if let Some(c) = ctor {
                    match c.kind() {
                        "identifier" | "member_expression" => self.names(c, RefKind::Call),
                        _ => self.visit(c),
                    }
                }
                args.into_iter().for_each(|a| self.visit(a));
            }
            "assignment_expression" => {
                if let (Some(l), Some(r)) = (child("left"), child("right")) {
                    self.visit(r);
                    if l.kind() == "member_expression"
                        && l.child_by_field_name("object").is_some_and(|o| o.kind() == "this")
                    {
                        let name = l.child_by_field_name("property").map_or("", |p| self.w.text(p)).to_string();
                        if !self.fields.iter().any(|f| f.0 == name) {
                            self.fields.push((name, self.expr_ty(r)));
                        }
                    } else {
                        self.visit(l);
                    }
                }
            }
            "member_expression" => self.names(node, RefKind::Value),
            "identifier" | "shorthand_property_identifier" => self.names(node, RefKind::Value),
            "type_identifier" | "nested_type_identifier" => self.names(node, RefKind::Type),
            "jsx_opening_element" | "jsx_self_closing_element" => {
                if let Some(n) = child("name") {
                    // Lowercase tags are DOM elements, not components.
                    let t = self.w.text(n);
                    if n.kind() == "member_expression" || t.starts_with(|c: char| c.is_uppercase()) {
                        self.names(n, RefKind::Call);
                    }
                }
                self.children(node, &["name"]);
            }
            "jsx_closing_element" => {}
            "jsx_attribute" => {
                let parts = kids(node);
                let name = parts.first().map_or("", |n| self.w.text(*n));
                if let Some(v) = parts.get(1) {
                    match string_value(*v, self.w.src) {
                        Some(s) if matches!(name, "className" | "class") => {
                            for c in s.split_whitespace() {
                                self.w.add(RawTarget::Style(format!(".{c}")), RefKind::Style, line(*v));
                            }
                        }
                        _ => self.visit(*v),
                    }
                }
            }
            "property_signature" | "method_signature" | "pair" => self.children(node, &["name", "key"]),
            "type_alias_declaration" | "interface_declaration" | "enum_declaration" => {
                if let Some(n) = child("name") {
                    self.w.bind(self.w.text(n), Ty::Unknown);
                }
                self.children(node, &["name", "type_parameters"]);
            }
            "function_type" | "constructor_type" => {
                self.w.push();
                self.function(node);
                self.w.pop();
            }
            "type_parameters" => {}
            "infer_type" | "predefined_type" | "meta_property" => {}
            "mapped_type_clause" | "index_signature" => self.children(node, &["name"]),
            _ => {
                for c in kids(node) {
                    self.visit(c);
                }
            }
        }
    }
}
