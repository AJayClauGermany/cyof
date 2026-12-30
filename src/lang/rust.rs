use super::*;
use crate::model::*;

/// Generic types that are looked through: `Option<Foo>` behaves like `Foo` for
/// the purpose of finding what a method call lands on.
const WRAPPERS: &[&str] = &["Option", "Result", "Box", "Rc", "Arc", "Cow", "Pin", "Ref", "RefMut"];

/// Collections whose first type argument is what they hold.
const LISTS: &[&str] =
    &["Vec", "VecDeque", "HashSet", "BTreeSet", "IndexSet", "BinaryHeap", "Iter", "IterMut", "IntoIter"];

/// Methods that hand back (roughly) their receiver.
const PASS_THROUGH: &[&str] = &[
    "unwrap",
    "expect",
    "clone",
    "as_ref",
    "as_mut",
    "as_deref",
    "as_deref_mut",
    "to_owned",
    "unwrap_or_default",
    "unwrap_or",
    "unwrap_or_else",
    "ok",
    "ok_or",
    "ok_or_else",
    "map_err",
    "context",
    "with_context",
    "borrow",
    "borrow_mut",
];

pub fn extract(src: &str, file: &mut SourceFile) {
    let Some(tree) = parse(tree_sitter_rust::LANGUAGE.into(), src) else {
        file.has_errors = true;
        return;
    };
    let root = tree.root_node();
    file.has_errors = root.has_error();
    let mut inner = vec![];
    for c in kids(root) {
        match c.kind() {
            "line_comment" | "block_comment" if text(c, src).starts_with("//!") => inner.push(comment_text(c, src)),
            "line_comment" | "block_comment" if text(c, src).starts_with("/*!") => inner.push(comment_text(c, src)),
            "line_comment" | "block_comment" | "inner_attribute_item" | "shebang" => {}
            _ => break,
        }
    }
    file.doc = join_doc(inner);
    declarations(root, src, file, None, false);
}

fn join_doc(lines: Vec<String>) -> Option<String> {
    let doc = lines.join("\n");
    (!doc.trim().is_empty()).then(|| dedent_doc(&doc))
}

fn dedent_doc(doc: &str) -> String {
    let indent =
        doc.lines().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let lines: Vec<&str> = doc.lines().map(|l| l.get(indent..).unwrap_or("").trim_end()).collect();
    lines.join("\n").trim().to_string()
}

fn comment_text(node: Node, src: &str) -> String {
    let t = text(node, src).trim_end();
    if let Some(t) = t.strip_prefix("///").or_else(|| t.strip_prefix("//!")) {
        return t.to_string();
    }
    let t = t.trim_start_matches("/**").trim_start_matches("/*!").trim_end_matches("*/");
    t.lines().map(|l| l.trim_start().strip_prefix('*').unwrap_or(l)).collect::<Vec<_>>().join("\n")
}

fn is_outer_doc(t: &str) -> bool {
    (t.starts_with("///") && !t.starts_with("////")) || (t.starts_with("/**") && !t.starts_with("/***"))
}

fn visibility(node: Node, src: &str) -> Vis {
    match child_of_kind(node, "visibility_modifier") {
        None => Vis::Private,
        Some(v) if text(v, src) == "pub" => Vis::Public,
        Some(_) => Vis::Restricted,
    }
}

/// Walks the declarations of a file, module, impl or trait body.
fn declarations(body: Node, src: &str, file: &mut SourceFile, parent: Option<usize>, in_test: bool) {
    let mut docs: Vec<String> = vec![];
    let mut attrs: Vec<Node> = vec![];
    let mut start: Option<u32> = None;
    for node in kids(body) {
        match node.kind() {
            "line_comment" | "block_comment" => {
                let t = text(node, src);
                if is_outer_doc(t) {
                    docs.push(comment_text(node, src));
                    start.get_or_insert(line(node));
                }
                continue;
            }
            "attribute_item" => {
                let t = text(node, src);
                match t.strip_prefix("#[doc").map(|r| r.trim_start().trim_start_matches('=').trim()) {
                    Some(d) if d.starts_with('"') => {
                        docs.push(d.trim_end_matches(']').trim().trim_matches('"').to_string())
                    }
                    _ => attrs.push(node),
                }
                start.get_or_insert(line(node));
                continue;
            }
            "use_declaration" => {
                let mut bindings = vec![];
                if let Some(arg) = node.child_by_field_name("argument") {
                    use_tree(arg, src, &[], &mut bindings);
                }
                file.imports.push(Import {
                    line: start.unwrap_or(line(node)),
                    end_line: end_line(node),
                    text: dedent(text(node, src)),
                    vis: visibility(node, src),
                    bindings,
                    parent,
                });
            }
            "extern_crate_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let name = text(name, src).to_string();
                    let local = node.child_by_field_name("alias").map_or(name.clone(), |a| text(a, src).into());
                    file.imports.push(Import {
                        line: line(node),
                        end_line: end_line(node),
                        text: text(node, src).to_string(),
                        vis: visibility(node, src),
                        bindings: vec![Binding { local, path: vec![name] }],
                        parent,
                    });
                }
            }
            "foreign_mod_item" => {
                if let Some(b) = node.child_by_field_name("body") {
                    declarations(b, src, file, parent, in_test);
                }
            }
            _ => declaration(node, src, file, parent, in_test, &docs, &attrs, start),
        }
        docs.clear();
        attrs.clear();
        start = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn declaration(
    node: Node,
    src: &str,
    file: &mut SourceFile,
    parent: Option<usize>,
    in_test: bool,
    docs: &[String],
    attrs: &[Node],
    start: Option<u32>,
) {
    let parent_kind = parent.map(|p| file.items[p].kind);
    let member = matches!(parent_kind, Some(Kind::Impl | Kind::Trait));
    let kind = match node.kind() {
        "function_item" | "function_signature_item" if member => Kind::Method,
        "function_item" | "function_signature_item" => Kind::Function,
        "struct_item" => Kind::Struct,
        "enum_item" => Kind::Enum,
        "union_item" => Kind::Union,
        "trait_item" => Kind::Trait,
        "impl_item" => Kind::Impl,
        "type_item" | "associated_type" => Kind::Type,
        "const_item" => Kind::Constant,
        "static_item" => Kind::Static,
        "macro_definition" => Kind::Macro,
        "mod_item" => Kind::Module,
        "expression_statement" | "macro_invocation" => {
            // An item-position macro call, e.g. `thread_local! { .. }`.
            let mut w = RustWalk::new(src);
            w.visit(node);
            match parent {
                Some(p) => file.items[p].refs.extend(w.w.refs),
                None => file.refs.extend(w.w.refs),
            }
            return;
        }
        _ => return,
    };
    let field = |f: &str| node.child_by_field_name(f);
    let name = match kind {
        Kind::Impl => {
            let ty = field("type").map_or("", |t| text(t, src));
            match field("trait") {
                Some(t) => format!("{} for {}", text(t, src), ty),
                None => ty.to_string(),
            }
        }
        _ => field("name").map_or("", |n| text(n, src)).to_string(),
    };
    let attr_text: Vec<&str> = attrs.iter().map(|a| text(*a, src)).collect();
    let test = in_test
        || attr_text.iter().any(|a| {
            let a = a.trim_start_matches("#[").trim_end_matches(']');
            a.starts_with("cfg(test)")
                || a.split(['(', ' ']).next().is_some_and(|p| p == "test" || p.ends_with("::test"))
        });
    let vis = match (kind, parent_kind) {
        (Kind::Impl, _) => Vis::Private, // settled below, from the type it is for
        (Kind::Macro, _) if attr_text.iter().any(|a| a.contains("macro_export")) => Vis::Public,
        // Trait members and trait impls are as visible as the trait.
        (_, Some(Kind::Trait)) => file.items[parent.unwrap()].vis,
        (_, Some(Kind::Impl)) if file.items[parent.unwrap()].impl_trait.is_some() => Vis::Public,
        _ => visibility(node, src),
    };
    let mut item = Item::new(name, kind, vis, start.unwrap_or(line(node)), end_line(node));
    item.parent = parent;
    item.test = test;
    item.doc = join_doc(docs.to_vec());
    if item.doc.is_none() && kind == Kind::Module {
        item.doc = field("body").and_then(|b| {
            join_doc(
                kids(b)
                    .into_iter()
                    .take_while(|c| text(*c, src).starts_with("//!"))
                    .map(|c| comment_text(c, src))
                    .collect(),
            )
        });
    }

    let body = field("body");
    let sig_end = match kind {
        Kind::Struct | Kind::Enum | Kind::Union | Kind::Type => node.end_byte(),
        Kind::Constant | Kind::Static => field("value").map_or(node.end_byte(), |v| v.start_byte()),
        Kind::Macro => field("name").map_or(node.end_byte(), |n| n.end_byte()),
        _ => body.map_or(node.end_byte(), |b| b.start_byte()),
    };
    let mut sig = signature(src, node.start_byte(), sig_end);
    if matches!(kind, Kind::Constant | Kind::Static) {
        sig = sig.trim_end().trim_end_matches('=').trim_end().to_string();
    }
    let shown: Vec<&str> = attr_text.iter().copied().filter(|a| !a.contains('\n')).collect();
    item.signature = shown.iter().map(|a| format!("{a}\n")).collect::<String>() + &sig;

    let mut w = RustWalk::new(src);
    if member {
        // Generics of the surrounding impl are in scope for its members.
        if let Some(owner) = node.parent().and_then(|b| b.parent()) {
            w.generics(owner);
            w.w.refs.clear();
        }
    }
    w.generics(node);
    match kind {
        Kind::Function | Kind::Method => {
            w.function(node);
            item.ty = field("return_type").map_or(Ty::External, |t| w.ty(t));
        }
        Kind::Struct | Kind::Enum | Kind::Union => {
            if let Some(b) = body {
                for f in kids(b).into_iter().filter(|f| f.kind() == "field_declaration") {
                    if let (Some(n), Some(t)) = (f.child_by_field_name("name"), f.child_by_field_name("type")) {
                        item.fields.push((text(n, src).to_string(), w.ty(t)));
                    }
                }
                // `Enum::Variant` is a value of the enum itself.
                for v in kids(b).into_iter().filter(|v| v.kind() == "enum_variant") {
                    if let Some(n) = v.child_by_field_name("name") {
                        item.fields.push((text(n, src).to_string(), Ty::SelfTy));
                    }
                }
                if b.kind() == "ordered_field_declaration_list" {
                    let types = kids(b).into_iter().filter(|c| {
                        !matches!(c.kind(), "visibility_modifier" | "attribute_item" | "line_comment" | "block_comment")
                    });
                    for (i, t) in types.enumerate() {
                        item.fields.push((i.to_string(), w.ty(t)));
                    }
                }
                w.visit(b);
            }
        }
        Kind::Type | Kind::Constant | Kind::Static => {
            if let Some(t) = field("type") {
                item.ty = w.ty(t);
                w.visit(t);
            }
            if let Some(v) = field("value") {
                w.visit(v);
            }
        }
        Kind::Trait => {
            if let Some(b) = field("bounds") {
                for t in kids(b) {
                    if let Ty::Path(p) = w.ty(t) {
                        item.bases.push(p);
                    }
                }
                w.visit(b);
            }
        }
        Kind::Impl => {
            if let Some(t) = field("type") {
                item.impl_of = Some(w.ty(t));
                w.visit(t);
            }
            if let Some(t) = field("trait") {
                item.impl_trait = Some(match w.ty(t) {
                    Ty::Path(p) => p,
                    _ => vec![text(t, src).to_string()],
                });
                w.visit(t);
            }
        }
        Kind::Module if body.is_none() => {
            let explicit = attr_text.iter().find_map(|a| {
                let v = a.strip_prefix("#[path")?.trim_start().strip_prefix('=')?;
                Some(v.trim_end_matches(']').trim().trim_matches('"').to_string())
            });
            item.mod_file = Some(explicit.unwrap_or_default());
        }
        _ => {}
    }
    item.refs = w.w.refs;
    item.local_uses = w.local_uses;
    // `const _` has no name to link to; its references still count.
    if item.name == "_" {
        file.refs.append(&mut item.refs);
        return;
    }
    file.items.push(item);
    let index = file.items.len() - 1;
    if let Some(b) = body.filter(|_| matches!(kind, Kind::Impl | Kind::Trait | Kind::Module)) {
        declarations(b, src, file, Some(index), test);
    }
    if kind == Kind::Impl {
        // An impl block belongs with its type; without one in this file, its
        // most visible member speaks for it.
        let own = match &file.items[index].impl_of {
            Some(Ty::Path(p)) => p.last().cloned(),
            _ => None,
        };
        let from_type = own.and_then(|n| {
            file.items.iter().find(|i| i.kind.is_type() && i.name == n && i.parent == parent).map(|i| i.vis)
        });
        let rank = |v: &Vis| *v as u8;
        let vis = from_type
            .or_else(|| file.children(Some(index)).map(|c| file.items[c].vis).min_by_key(rank))
            .unwrap_or(Vis::Public);
        file.items[index].vis = vis;
    }
}

fn use_tree(node: Node, src: &str, prefix: &[String], out: &mut Vec<Binding>) {
    let join = |n: Node| -> Vec<String> {
        let mut p = prefix.to_vec();
        p.extend(segments(text(n, src)));
        p
    };
    match node.kind() {
        "use_list" => {
            for c in kids(node) {
                use_tree(c, src, prefix, out);
            }
        }
        "scoped_use_list" => {
            let p = node.child_by_field_name("path").map_or(prefix.to_vec(), join);
            if let Some(l) = node.child_by_field_name("list") {
                use_tree(l, src, &p, out);
            }
        }
        "use_as_clause" => {
            if let (Some(p), Some(a)) = (node.child_by_field_name("path"), node.child_by_field_name("alias")) {
                out.push(Binding { local: text(a, src).to_string(), path: join(p) });
            }
        }
        "use_wildcard" => {
            let p = kids(node).first().map_or(prefix.to_vec(), |c| join(*c));
            out.push(Binding { local: "*".into(), path: p });
        }
        "self" if !prefix.is_empty() => {
            out.push(Binding { local: prefix[prefix.len() - 1].clone(), path: prefix.to_vec() });
        }
        "identifier" | "scoped_identifier" | "crate" | "self" | "super" => {
            let p = join(node);
            out.push(Binding { local: p.last().cloned().unwrap_or_default(), path: p });
        }
        _ => {}
    }
}

/// `a::<T>::b` → `[a, b]`.
fn segments(path: &str) -> Vec<String> {
    let mut depth = 0;
    let flat: String = path
        .chars()
        .filter(|c| {
            match c {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    return false;
                }
                _ => {}
            }
            depth == 0 && !c.is_whitespace()
        })
        .collect();
    flat.split("::").filter(|s| !s.is_empty()).map(|s| s.strip_prefix("r#").unwrap_or(s).to_string()).collect()
}

struct RustWalk<'s> {
    w: Walk<'s>,
    local_uses: Vec<Binding>,
    /// What the closure about to be visited will be called with.
    passed: Option<Ty>,
}

impl<'s> RustWalk<'s> {
    fn new(src: &'s str) -> RustWalk<'s> {
        RustWalk { w: Walk::new(src), local_uses: vec![], passed: None }
    }

    /// Binds type parameters; `T: Trait` makes `T` behave like the trait.
    fn generics(&mut self, node: Node) {
        if let Some(params) = node.child_by_field_name("type_parameters") {
            for p in kids(params) {
                let Some(name) = p.child_by_field_name("name") else { continue };
                let bound = p.child_by_field_name("bounds");
                self.bind_generic(name, bound);
                if let Some(b) = bound {
                    self.visit(b);
                }
            }
        }
        if let Some(clause) = child_of_kind(node, "where_clause") {
            for p in kids(clause) {
                if let (Some(l), Some(b)) = (p.child_by_field_name("left"), p.child_by_field_name("bounds")) {
                    if l.kind() == "type_identifier" && self.w.local(self.w.text(l)).is_some() {
                        self.bind_generic(l, Some(b));
                    }
                    self.visit(b);
                }
            }
        }
    }

    fn bind_generic(&mut self, name: Node, bounds: Option<Node>) {
        let ty = bounds
            .into_iter()
            .flat_map(kids)
            .find(|b| matches!(b.kind(), "type_identifier" | "scoped_type_identifier" | "generic_type"))
            .map_or(Ty::External, |b| self.ty(b));
        self.w.bind(self.w.text(name), ty);
    }

    fn function(&mut self, node: Node) {
        if let Some(params) = node.child_by_field_name("parameters") {
            self.params(params);
        }
        if let Some(r) = node.child_by_field_name("return_type") {
            self.visit(r);
        }
        if let Some(b) = node.child_by_field_name("body") {
            self.visit(b);
        }
    }

    fn params(&mut self, params: Node) {
        for p in kids(params) {
            match p.kind() {
                "parameter" => {
                    let ty = p.child_by_field_name("type");
                    if let Some(t) = ty {
                        self.visit(t);
                    }
                    let ty = ty.map_or(Ty::Unknown, |t| self.ty(t));
                    if let Some(pat) = p.child_by_field_name("pattern") {
                        self.pattern(pat, ty);
                    }
                }
                "self_parameter" | "attribute_item" => {}
                _ => self.pattern(p, Ty::Unknown),
            }
        }
    }

    fn ty(&self, node: Node) -> Ty {
        match node.kind() {
            "type_identifier" | "identifier" => {
                let name = self.w.text(node);
                if name == "Self" {
                    return Ty::SelfTy;
                }
                match self.w.local(name) {
                    Some(t) => t.clone(),
                    None => Ty::Path(vec![name.to_string()]),
                }
            }
            "scoped_type_identifier" | "scoped_identifier" => {
                let p = segments(self.w.text(node));
                if p.first().is_some_and(|s| s == "Self") { Ty::Unknown } else { Ty::Path(p) }
            }
            "generic_type" => {
                let Some(base) = node.child_by_field_name("type") else { return Ty::Unknown };
                let name = self.w.text(base).rsplit("::").next().unwrap_or("");
                let list = LISTS.contains(&name);
                if list || WRAPPERS.contains(&name) {
                    let args = node.child_by_field_name("type_arguments").map(kids).unwrap_or_default();
                    let inner = args.into_iter().find(|a| a.kind() != "lifetime").map_or(Ty::Unknown, |a| self.ty(a));
                    return if list { Ty::List(Box::new(inner)) } else { inner };
                }
                self.ty(base)
            }
            "reference_type" | "pointer_type" => node.child_by_field_name("type").map_or(Ty::Unknown, |t| self.ty(t)),
            "dynamic_type" | "abstract_type" => {
                let Some(t) = node.child_by_field_name("trait") else { return Ty::Unknown };
                // `impl Iterator<Item = Foo>`
                let item = t
                    .child_by_field_name("type_arguments")
                    .and_then(|a| child_of_kind(a, "type_binding"))
                    .filter(|_| self.w.text(t).contains("Iterator<"))
                    .and_then(|b| b.child_by_field_name("type"));
                item.map_or_else(|| self.ty(t), |i| Ty::List(Box::new(self.ty(i))))
            }
            "bounded_type" | "higher_ranked_trait_bound" => kids(node).first().map_or(Ty::Unknown, |t| self.ty(*t)),
            "array_type" => Ty::List(Box::new(node.child_by_field_name("element").map_or(Ty::Unknown, |t| self.ty(t)))),
            "primitive_type" | "tuple_type" | "unit_type" | "function_type" | "never_type" => Ty::External,
            _ => Ty::Unknown,
        }
    }

    fn expr_ty(&self, node: Node) -> Ty {
        let child = |f: &str| node.child_by_field_name(f);
        let first = || kids(node).into_iter().find(|c| c.kind() != "mutable_specifier");
        match node.kind() {
            "self" => Ty::SelfTy,
            "identifier" => {
                let name = self.w.text(node);
                match self.w.local(name) {
                    Some(t) => t.clone(),
                    None => Ty::Path(vec![name.to_string()]),
                }
            }
            "scoped_identifier" => Ty::Path(segments(self.w.text(node))),
            "field_expression" => match (child("value"), child("field")) {
                (Some(v), Some(f)) => Ty::Field(Box::new(self.expr_ty(v)), self.w.text(f).to_string()),
                _ => Ty::Unknown,
            },
            "call_expression" => {
                let Some(mut f) = child("function") else { return Ty::Unknown };
                if f.kind() == "generic_function" {
                    let Some(inner) = f.child_by_field_name("function") else { return Ty::Unknown };
                    f = inner;
                }
                if f.kind() == "field_expression" {
                    let (Some(v), Some(m)) = (f.child_by_field_name("value"), f.child_by_field_name("field")) else {
                        return Ty::Unknown;
                    };
                    let recv = self.expr_ty(v);
                    let m = self.w.text(m);
                    return if PASS_THROUGH.contains(&m) {
                        recv
                    } else {
                        Ty::MethodCall(Box::new(recv), m.to_string())
                    };
                }
                let p = segments(self.w.text(f));
                match p.first().map(String::as_str) {
                    None => Ty::Unknown,
                    Some("Self") if p.len() == 1 => Ty::SelfTy,
                    Some("Self") => Ty::MethodCall(Box::new(Ty::SelfTy), p[1].clone()),
                    Some("Some" | "Ok") if p.len() == 1 => child("arguments")
                        .and_then(|a| kids(a).first().copied())
                        .map_or(Ty::Unknown, |a| self.expr_ty(a)),
                    Some(n) if p.len() == 1 && self.w.local(n).is_some() => Ty::Unknown,
                    _ => Ty::Call(p),
                }
            }
            "index_expression" => {
                let parts = kids(node);
                let range = parts.get(1).is_some_and(|i| i.kind() == "range_expression");
                let base = parts.first().map_or(Ty::Unknown, |c| self.expr_ty(*c));
                if range { base } else { Ty::Elem(Box::new(base)) }
            }
            "struct_expression" => child("name").map_or(Ty::Unknown, |n| self.ty(n)),
            "try_expression"
            | "await_expression"
            | "parenthesized_expression"
            | "reference_expression"
            | "unary_expression" => first().map_or(Ty::Unknown, |c| self.expr_ty(c)),
            "type_cast_expression" => child("type").map_or(Ty::Unknown, |t| self.ty(t)),
            "string_literal" | "raw_string_literal" | "integer_literal" | "float_literal" | "char_literal"
            | "boolean_literal" | "array_expression" | "tuple_expression" | "macro_invocation" | "range_expression"
            | "closure_expression" => Ty::External,
            _ => Ty::Unknown,
        }
    }

    /// Records the paths a pattern mentions and binds the names it introduces.
    fn pattern(&mut self, node: Node, ty: Ty) {
        match node.kind() {
            "identifier" => {
                let name = self.w.text(node);
                if name.chars().next().is_some_and(char::is_uppercase) {
                    self.path(node, RefKind::Value);
                } else {
                    self.w.bind(name, ty);
                }
            }
            "shorthand_field_identifier" => self.w.bind(self.w.text(node), Ty::Unknown),
            "scoped_identifier" => self.path(node, RefKind::Value),
            "tuple_struct_pattern" => {
                let head = node.child_by_field_name("type");
                let wrapper = head.is_some_and(|h| matches!(self.w.text(h), "Some" | "Ok" | "Box"));
                if let Some(h) = head {
                    self.path(h, RefKind::Type);
                }
                for c in kids(node).into_iter().filter(|c| Some(*c) != head) {
                    self.pattern(c, if wrapper { ty.clone() } else { Ty::Unknown });
                }
            }
            "struct_pattern" => {
                let head = node.child_by_field_name("type");
                let owner = head.map_or(Ty::Unknown, |h| self.ty(h));
                if let Some(h) = head {
                    self.path(h, RefKind::Type);
                }
                for f in kids(node).into_iter().filter(|c| c.kind() == "field_pattern") {
                    let Some(name) = f.child_by_field_name("name") else { continue };
                    let fty = Ty::Field(Box::new(owner.clone()), self.w.text(name).to_string());
                    match f.child_by_field_name("pattern") {
                        Some(p) => self.pattern(p, fty),
                        None => self.w.bind(self.w.text(name), fty),
                    }
                }
            }
            "match_pattern" => {
                let cond = node.child_by_field_name("condition");
                for c in kids(node).into_iter().filter(|c| Some(*c) != cond) {
                    self.pattern(c, ty.clone());
                }
                if let Some(c) = cond {
                    self.visit(c);
                }
            }
            "mut_pattern" | "ref_pattern" | "reference_pattern" | "captured_pattern" | "or_pattern" => {
                for c in kids(node) {
                    self.pattern(c, ty.clone());
                }
            }
            "macro_invocation" => self.visit(node),
            "mutable_specifier" | "line_comment" | "block_comment" => {}
            _ => {
                for c in kids(node) {
                    self.pattern(c, Ty::Unknown);
                }
            }
        }
    }

    fn path(&mut self, node: Node, kind: RefKind) {
        let t = self.w.text(node);
        let segs = segments(t);
        let at = line(node);
        let Some(first) = segs.first() else {
            // `<T as Trait>::name`
            for c in kids(node) {
                self.visit(c);
            }
            return;
        };
        if first == "Self" {
            if let Some(m) = segs.get(1) {
                self.w.add(RawTarget::Member(Ty::SelfTy, m.clone()), kind, at);
            }
            return;
        }
        // A variable cannot be a path's prefix: `parse::run()` is the module
        // even where `parse` is also a local.
        let variable = segs.len() > 1 && first.starts_with(|c: char| c.is_lowercase());
        if let Some(ty) = self.w.local(first).filter(|_| !variable) {
            // `T::method()` where `T: Trait`.
            if let (Some(m), Ty::Path(_)) = (segs.get(1), ty) {
                let ty = ty.clone();
                self.w.add(RawTarget::Member(ty, m.clone()), kind, at);
            }
            return;
        }
        self.w.add(RawTarget::Path(segs), kind, at);
    }

    fn visit(&mut self, node: Node) {
        let child = |f: &str| node.child_by_field_name(f);
        match node.kind() {
            "line_comment" | "block_comment" | "attribute_item" | "visibility_modifier" => {}
            "block" | "declaration_list" => {
                self.w.push();
                for c in kids(node) {
                    self.visit(c);
                }
                self.w.pop();
            }
            "function_item" => {
                if let Some(n) = child("name") {
                    self.w.bind(self.w.text(n), Ty::Unknown);
                }
                self.w.push();
                self.generics(node);
                self.function(node);
                self.w.pop();
            }
            "use_declaration" => {
                if let Some(a) = child("argument") {
                    use_tree(a, self.w.src, &[], &mut self.local_uses);
                }
            }
            "let_declaration" => {
                for f in ["type", "value", "alternative"] {
                    if let Some(c) = child(f) {
                        self.visit(c);
                    }
                }
                let ty = child("type")
                    .map(|t| self.ty(t))
                    .or_else(|| child("value").map(|v| self.expr_ty(v)))
                    .unwrap_or(Ty::Unknown);
                if let Some(p) = child("pattern") {
                    self.pattern(p, ty);
                }
            }
            "let_condition" => {
                let mut ty = Ty::Unknown;
                if let Some(v) = child("value") {
                    self.visit(v);
                    ty = self.expr_ty(v);
                }
                if let Some(p) = child("pattern") {
                    self.pattern(p, ty);
                }
            }
            "if_expression" | "while_expression" => {
                self.w.push();
                for c in kids(node) {
                    self.visit(c);
                }
                self.w.pop();
            }
            "for_expression" => {
                if let Some(v) = child("value") {
                    self.visit(v);
                }
                self.w.push();
                if let Some(p) = child("pattern") {
                    let over = child("value").map_or(Ty::Unknown, |v| self.expr_ty(v));
                    self.pattern(p, Ty::Elem(Box::new(over)));
                }
                if let Some(b) = child("body") {
                    self.visit(b);
                }
                self.w.pop();
            }
            "match_expression" => {
                let ty = child("value").map_or(Ty::Unknown, |v| self.expr_ty(v));
                if let Some(v) = child("value") {
                    self.visit(v);
                }
                for arm in child("body").map(kids).unwrap_or_default() {
                    if arm.kind() != "match_arm" {
                        continue;
                    }
                    self.w.push();
                    if let Some(p) = arm.child_by_field_name("pattern") {
                        self.pattern(p, ty.clone());
                    }
                    if let Some(v) = arm.child_by_field_name("value") {
                        self.visit(v);
                    }
                    self.w.pop();
                }
            }
            "closure_expression" => {
                self.w.push();
                let gets = self.passed.take().unwrap_or(Ty::Unknown);
                if let Some(p) = child("parameters") {
                    for (i, p) in kids(p).into_iter().enumerate() {
                        let gets = if i == 0 { gets.clone() } else { Ty::Unknown };
                        match (p.child_by_field_name("type"), p.child_by_field_name("pattern")) {
                            (Some(t), Some(pat)) => {
                                self.visit(t);
                                let ty = self.ty(t);
                                self.pattern(pat, ty);
                            }
                            _ => self.pattern(p, gets),
                        }
                    }
                }
                if let Some(b) = child("body") {
                    self.visit(b);
                }
                self.w.pop();
            }
            "call_expression" => {
                let Some(mut f) = child("function") else { return };
                let mut type_args = None;
                let mut gives = None;
                if f.kind() == "generic_function" {
                    type_args = f.child_by_field_name("type_arguments");
                    if let Some(inner) = f.child_by_field_name("function") {
                        f = inner;
                    }
                }
                match f.kind() {
                    "identifier" | "scoped_identifier" => self.path(f, RefKind::Call),
                    "field_expression" => {
                        if let (Some(v), Some(m)) = (f.child_by_field_name("value"), f.child_by_field_name("field")) {
                            self.visit(v);
                            let recv = self.expr_ty(v);
                            let name = self.w.text(m).to_string();
                            if CALLBACKS.contains(&name.as_str()) {
                                gives = Some(Ty::Inner(Box::new(recv.clone())));
                            }
                            self.w.add(RawTarget::Member(recv, name), RefKind::Call, line(m));
                        }
                    }
                    _ => self.visit(f),
                }
                if let Some(t) = type_args {
                    self.visit(t);
                }
                for a in child("arguments").map(kids).unwrap_or_default() {
                    self.passed = gives.clone().filter(|_| a.kind() == "closure_expression");
                    self.visit(a);
                }
            }
            "macro_invocation" => {
                if let Some(m) = child("macro") {
                    self.w.add(RawTarget::Path(segments(self.w.text(m))), RefKind::Macro, line(m));
                }
                if let Some(t) = child_of_kind(node, "token_tree") {
                    self.tokens(t);
                }
            }
            "struct_expression" => {
                if let Some(n) = child("name") {
                    self.visit(n);
                }
                if let Some(b) = child("body") {
                    self.visit(b);
                }
            }
            "field_initializer" => {
                if let Some(v) = child("value") {
                    self.visit(v);
                }
            }
            "field_expression" => {
                if let Some(v) = child("value") {
                    self.visit(v);
                }
            }
            "identifier" => self.path(node, RefKind::Value),
            "scoped_identifier" => self.path(node, RefKind::Value),
            "type_identifier" | "scoped_type_identifier" => self.path(node, RefKind::Type),
            "field_declaration" => {
                if let Some(t) = child("type") {
                    self.visit(t);
                }
            }
            "enum_variant" => {
                for f in ["body", "value"] {
                    if let Some(b) = child(f) {
                        self.visit(b);
                    }
                }
            }
            "type_binding" => {
                if let Some(t) = child("type") {
                    self.visit(t);
                }
            }
            "lifetime" | "label" | "macro_definition" | "const_parameter" => {}
            "struct_item" | "enum_item" | "impl_item" | "trait_item" | "const_item" | "static_item" | "type_item"
            | "mod_item" => {
                // Items local to a function: their contents belong to it.
                if let Some(n) = child("name") {
                    self.w.bind(self.w.text(n), Ty::Unknown);
                }
                if let Some(b) = child("body").or(child("value")) {
                    self.visit(b);
                }
            }
            _ => {
                for c in kids(node) {
                    self.visit(c);
                }
            }
        }
    }

    /// Macro input is unparsed tokens. Recover `path(..)`, `.method(..)` and
    /// capitalised paths; the resolver drops whatever names nothing.
    fn tokens(&mut self, tree: Node) {
        let mut cursor = tree.walk();
        let toks: Vec<Node> = tree.children(&mut cursor).collect();
        let is = |i: usize, s: &str| toks.get(i).is_some_and(|t| self.w.src.get(t.byte_range()) == Some(s));
        let mut found: Vec<(RawTarget, RefKind, u32)> = vec![];
        let mut i = 0;
        while i < toks.len() {
            let t = toks[i];
            if matches!(t.kind(), "identifier" | "crate" | "super" | "self") {
                let after_dot = i > 0 && is(i - 1, ".");
                let mut segs = vec![self.w.text(t).to_string()];
                while is(i + 1, "::") && toks.get(i + 2).is_some_and(|n| n.kind() == "identifier") {
                    segs.push(self.w.text(toks[i + 2]).to_string());
                    i += 2;
                }
                let called =
                    toks.get(i + 1).is_some_and(|n| n.kind() == "token_tree" && self.w.text(*n).starts_with('('));
                let type_like = segs.iter().any(|s| s.starts_with(|c: char| c.is_uppercase()));
                let key = is(i + 1, ":") || is(i + 1, "=");
                if after_dot {
                    if called && segs.len() == 1 {
                        let recv = match toks.get(i.wrapping_sub(2)) {
                            Some(r) if r.kind() == "self" => Ty::SelfTy,
                            Some(r) if r.kind() == "identifier" && !(i >= 3 && is(i - 3, ".")) => {
                                self.w.local(self.w.text(*r)).cloned().unwrap_or(Ty::Unknown)
                            }
                            _ => Ty::Unknown,
                        };
                        if recv != Ty::Unknown {
                            found.push((RawTarget::Member(recv, segs.remove(0)), RefKind::Call, line(t)));
                        }
                    }
                } else if segs[0] == "Self" {
                    if let Some(m) = segs.get(1) {
                        found.push((RawTarget::Member(Ty::SelfTy, m.clone()), RefKind::Call, line(t)));
                    }
                } else if (segs.len() > 1 || self.w.local(&segs[0]).is_none())
                    && !key
                    && (called || type_like || segs.len() > 1)
                {
                    let kind = if called { RefKind::Call } else { RefKind::Value };
                    found.push((RawTarget::Path(segs), kind, line(t)));
                }
            }
            i += 1;
        }
        for (target, kind, line) in found {
            self.w.refs.push(RawRef { target, kind, line, tentative: true });
        }
        for t in toks.into_iter().filter(|t| t.kind() == "token_tree") {
            self.tokens(t);
        }
    }
}
