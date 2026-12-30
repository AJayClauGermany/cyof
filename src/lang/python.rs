use super::*;
use crate::model::*;

const WRAPPERS: &[&str] = &["Optional", "Annotated", "Final", "ClassVar", "Type", "type", "Awaitable"];

const LISTS: &[&str] = &[
    "list",
    "List",
    "set",
    "Set",
    "frozenset",
    "FrozenSet",
    "Sequence",
    "Iterable",
    "Iterator",
    "Collection",
    "deque",
    "MutableSequence",
    "Generator",
    "AbstractSet",
];

pub fn extract(src: &str, file: &mut SourceFile) {
    let Some(tree) = parse(tree_sitter_python::LANGUAGE.into(), src) else {
        file.has_errors = true;
        return;
    };
    let root = tree.root_node();
    file.has_errors = root.has_error();
    file.doc = docstring(root, src);
    let mut top = PyWalk::new(src, None);
    block(root, src, file, None, &mut top, true);
    file.refs = top.w.refs;
    // `__all__` is Python's own statement of what is public.
    if let Some(all) = dunder_all(root, src) {
        for i in file.items.iter_mut().filter(|i| i.parent.is_none()) {
            i.vis = if all.contains(&i.name) { Vis::Public } else { Vis::Private };
        }
    }
}

fn docstring(body: Node, src: &str) -> Option<String> {
    let first = kids(body).into_iter().find(|c| c.kind() != "comment")?;
    let s =
        kids(first).into_iter().next().filter(|s| first.kind() == "expression_statement" && s.kind() == "string")?;
    let raw: String = kids(s).into_iter().filter(|c| c.kind() == "string_content").map(|c| text(c, src)).collect();
    let doc = dedent(raw.trim_start());
    let doc = doc.trim();
    (!doc.is_empty()).then(|| doc.to_string())
}

fn dunder_all(root: Node, src: &str) -> Option<Vec<String>> {
    let mut names = vec![];
    let mut seen = false;
    for s in kids(root) {
        let Some(a) = kids(s).into_iter().next().filter(|a| matches!(a.kind(), "assignment" | "augmented_assignment"))
        else {
            continue;
        };
        if a.child_by_field_name("left").map(|l| text(l, src)) != Some("__all__") {
            continue;
        }
        seen = true;
        for item in a.child_by_field_name("right").map(kids).unwrap_or_default() {
            names.extend(child_of_kind(item, "string_content").map(|c| text(c, src).to_string()));
        }
    }
    seen.then_some(names)
}

/// Leading underscore means internal; dunders are part of the protocol.
fn visibility(name: &str) -> Vis {
    if name.starts_with('_') && !(name.starts_with("__") && name.ends_with("__")) { Vis::Private } else { Vis::Public }
}

/// Module and class bodies. `if`/`try` at this level still declare names.
fn block(body: Node, src: &str, file: &mut SourceFile, parent: Option<usize>, top: &mut PyWalk, declare: bool) {
    for node in kids(body) {
        statement(node, src, file, parent, top, declare);
    }
}

fn statement(node: Node, src: &str, file: &mut SourceFile, parent: Option<usize>, top: &mut PyWalk, declare: bool) {
    match node.kind() {
        "comment" | "pass_statement" => {}
        "import_statement" | "import_from_statement" | "future_import_statement" => {
            file.imports.push(Import {
                line: line(node),
                end_line: end_line(node),
                text: dedent(text(node, src)),
                vis: Vis::Private,
                bindings: import_bindings(node, src),
                parent,
            });
        }
        "function_definition" | "class_definition" => definition(node, node, src, file, parent),
        "decorated_definition" => {
            if let Some(d) = node.child_by_field_name("definition") {
                definition(d, node, src, file, parent);
            }
        }
        "if_statement" | "try_statement" | "with_statement" | "else_clause" | "elif_clause" | "except_clause"
        | "finally_clause" | "block" => {
            let guard = node.kind() == "if_statement"
                && node.child_by_field_name("condition").is_some_and(|c| {
                    let t = text(c, src);
                    t.contains("__name__") && t.contains("__main__")
                });
            if guard {
                file.main_guard.get_or_insert(line(node));
            }
            for c in kids(node) {
                match c.kind() {
                    "block" | "else_clause" | "elif_clause" | "except_clause" | "finally_clause" => {
                        statement(c, src, file, parent, top, declare && !guard)
                    }
                    _ if node.kind() == "block" => statement(c, src, file, parent, top, declare),
                    _ => top.visit(c),
                }
            }
        }
        "type_alias_statement" => {
            if let (Some(l), Some(r)) = (node.child_by_field_name("left"), node.child_by_field_name("right")) {
                let name = text(l, src);
                let mut item = Item::new(name, Kind::Type, visibility(name), line(node), end_line(node));
                item.parent = parent;
                item.signature = dedent(text(node, src));
                let mut w = PyWalk::new(src, None);
                item.ty = w.ty(r);
                w.visit(r);
                item.refs = w.w.refs;
                file.items.push(item);
            }
        }
        "expression_statement" => {
            let Some(e) = kids(node).first().copied() else { return };
            let left = (e.kind() == "assignment").then(|| e.child_by_field_name("left")).flatten();
            match left {
                Some(l) if declare && l.kind() == "identifier" && text(l, src) != "__all__" => {
                    assignment(e, l, node, src, file, parent)
                }
                Some(l) if declare && l.kind() == "pattern_list" => {
                    for n in kids(l).into_iter().filter(|n| n.kind() == "identifier") {
                        assignment(e, n, node, src, file, parent);
                    }
                }
                _ if e.kind() == "string" => {}
                _ => match parent {
                    Some(p) => {
                        let mut w = PyWalk::new(src, None);
                        w.visit(e);
                        file.items[p].refs.extend(w.w.refs);
                    }
                    None => top.visit(e),
                },
            }
        }
        _ => top.visit(node),
    }
}

fn assignment(e: Node, name: Node, stmt: Node, src: &str, file: &mut SourceFile, parent: Option<usize>) {
    let mut w = PyWalk::new(src, None);
    let ann = e.child_by_field_name("type");
    let value = e.child_by_field_name("right");
    let ty = match (ann, value) {
        (Some(t), _) => w.ty(t),
        (_, Some(v)) if e.child_by_field_name("left") == Some(name) => w.expr_ty(v),
        _ => Ty::Unknown,
    };
    for n in [ann, value].into_iter().flatten() {
        w.visit(n);
    }
    let name = text(name, src);
    if let Some(p) = parent {
        // Class attributes: known to the class, not items of their own.
        file.items[p].fields.push((name.to_string(), ty));
        file.items[p].refs.extend(w.w.refs);
        return;
    }
    if let Some(prev) = file.items.iter_mut().find(|i| i.parent.is_none() && i.name == name && i.kind == Kind::Variable)
    {
        prev.refs.extend(w.w.refs);
        return;
    }
    let full = dedent(text(stmt, src));
    let mut item = Item::new(name, Kind::Variable, visibility(name), line(stmt), end_line(stmt));
    item.signature = if full.len() <= 100 && !full.contains('\n') {
        full
    } else {
        let head = ann.map_or(String::new(), |t| format!(": {}", text(t, src)));
        format!("{name}{head} = …")
    };
    item.ty = ty;
    item.refs = w.w.refs;
    file.items.push(item);
}

fn definition(node: Node, outer: Node, src: &str, file: &mut SourceFile, parent: Option<usize>) {
    let (Some(name), Some(body)) = (node.child_by_field_name("name"), node.child_by_field_name("body")) else { return };
    let name = text(name, src);
    let is_class = node.kind() == "class_definition";
    let in_class = parent.is_some_and(|p| file.items[p].kind == Kind::Class);
    let kind = match (is_class, in_class) {
        (true, _) => Kind::Class,
        (_, true) => Kind::Method,
        _ => Kind::Function,
    };
    let mut item = Item::new(name, kind, visibility(name), line(outer), end_line(outer));
    item.parent = parent;
    item.doc = docstring(body, src);
    item.signature = signature(src, outer.start_byte(), body.start_byte()).trim_end().trim_end_matches(':').to_string();
    item.test = (kind == Kind::Function && name.starts_with("test_")) || (is_class && name.starts_with("Test"));

    let mut decorators = PyWalk::new(src, None);
    let mut is_static = false;
    for d in kids(outer).into_iter().filter(|d| d.kind() == "decorator") {
        is_static |= text(d, src).trim() == "@staticmethod";
        decorators.visit(d);
    }
    item.refs = decorators.w.refs;

    if is_class {
        let mut w = PyWalk::new(src, None);
        if let Some(s) = node.child_by_field_name("superclasses") {
            for b in kids(s) {
                if b.kind() != "keyword_argument"
                    && let Ty::Path(p) = w.ty(b)
                {
                    item.bases.push(p);
                }
                w.visit(b);
            }
        }
        item.refs.extend(w.w.refs);
        file.items.push(item);
        let index = file.items.len() - 1;
        let mut inner = PyWalk::new(src, None);
        block(body, src, file, Some(index), &mut inner, true);
        file.items[index].refs.extend(inner.w.refs);
        return;
    }

    let receiver = (in_class && !is_static)
        .then(|| node.child_by_field_name("parameters").and_then(|p| kids(p).first().copied()))
        .flatten()
        .map(|p| text(p, src).split(':').next().unwrap_or("").trim().to_string());
    let mut w = PyWalk::new(src, receiver);
    w.function(node);
    item.ty = node.child_by_field_name("return_type").map_or(Ty::Unknown, |t| w.ty(t));
    item.refs.extend(w.w.refs);
    item.local_uses = w.local_uses;
    if let Some(p) = parent.filter(|_| in_class) {
        // `@property` reads like a field.
        if text(outer, src).starts_with("@property") || text(outer, src).starts_with("@cached_property") {
            file.items[p].fields.push((name.to_string(), item.ty.clone()));
        }
        for (n, t) in w.fields {
            if !file.items[p].fields.iter().any(|f| f.0 == n) {
                file.items[p].fields.push((n, t));
            }
        }
    }
    file.items.push(item);
}

fn import_bindings(node: Node, src: &str) -> Vec<Binding> {
    let module = node.child_by_field_name("module_name");
    let mut cursor = node.walk();
    let names: Vec<Node> = node.children_by_field_name("name", &mut cursor).collect();
    let mut out = vec![];
    if node.kind() == "future_import_statement" {
        return out;
    }
    let bare = |n: Node| text(n, src).split_whitespace().collect::<String>();
    if let Some(m) = module {
        let m = bare(m);
        if child_of_kind(node, "wildcard_import").is_some() {
            return vec![Binding { local: "*".into(), path: vec![m, "*".into()] }];
        }
        for n in names {
            let (name, local) = match (n.child_by_field_name("name"), n.child_by_field_name("alias")) {
                (Some(a), Some(b)) => (bare(a), bare(b)),
                _ => (bare(n), bare(n)),
            };
            out.push(Binding { local, path: vec![m.clone(), name] });
        }
    } else {
        for n in names {
            match (n.child_by_field_name("name"), n.child_by_field_name("alias")) {
                (Some(a), Some(b)) => out.push(Binding { local: bare(b), path: vec![bare(a)] }),
                // `import a.b` binds `a`, but makes `a.b` reachable.
                _ => out.push(Binding { local: bare(n), path: vec![bare(n)] }),
            }
        }
    }
    out
}

fn attr_path(node: Node, src: &str) -> Option<Vec<String>> {
    match node.kind() {
        "identifier" => Some(vec![text(node, src).to_string()]),
        "attribute" => {
            let mut p = attr_path(node.child_by_field_name("object")?, src)?;
            p.push(text(node.child_by_field_name("attribute")?, src).to_string());
            Some(p)
        }
        _ => None,
    }
}

struct PyWalk<'s> {
    w: Walk<'s>,
    receiver: Option<String>,
    fields: Vec<(String, Ty)>,
    local_uses: Vec<Binding>,
}

impl<'s> PyWalk<'s> {
    fn new(src: &'s str, receiver: Option<String>) -> PyWalk<'s> {
        PyWalk { w: Walk::new(src), receiver, fields: vec![], local_uses: vec![] }
    }

    fn is_receiver(&self, node: Node) -> bool {
        node.kind() == "identifier" && self.receiver.as_deref() == Some(self.w.text(node))
    }

    fn ty(&self, node: Node) -> Ty {
        match node.kind() {
            "type" => kids(node).first().map_or(Ty::Unknown, |t| self.ty(*t)),
            "identifier" => match self.w.text(node) {
                "str" | "int" | "float" | "bool" | "bytes" | "dict" | "list" | "set" | "tuple" | "object" | "Any"
                | "List" | "Dict" | "Set" | "Tuple" | "None" => Ty::External,
                "Self" => Ty::SelfTy,
                n => Ty::Path(vec![n.to_string()]),
            },
            "none" => Ty::External,
            "attribute" => attr_path(node, self.w.src).map_or(Ty::Unknown, Ty::Path),
            // Forward references: `x: "Foo"`.
            "string" => {
                let t = self.w.text(node).trim_matches(['"', '\'']);
                let simple = !t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.');
                if simple { Ty::Path(t.split('.').map(String::from).collect()) } else { Ty::Unknown }
            }
            "generic_type" | "subscript" => {
                let parts = kids(node);
                let head = parts.first().map_or("", |h| self.w.text(*h));
                let head = head.rsplit('.').next().unwrap_or("");
                let list = LISTS.contains(&head);
                if list || WRAPPERS.contains(&head) {
                    let arg = parts.get(1).copied();
                    let arg = match arg {
                        Some(a) if a.kind() == "type_parameter" => kids(a).first().copied(),
                        a => a,
                    };
                    let inner = arg.map_or(Ty::Unknown, |a| self.ty(a));
                    return if list { Ty::List(Box::new(inner)) } else { inner };
                }
                parts.first().map_or(Ty::Unknown, |h| self.ty(*h))
            }
            // `Foo | None`
            "binary_operator" | "union_type" => {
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
            _ => Ty::Unknown,
        }
    }

    fn expr_ty(&self, node: Node) -> Ty {
        match node.kind() {
            _ if self.is_receiver(node) => Ty::SelfTy,
            "identifier" => match self.w.local(self.w.text(node)) {
                Some(t) => t.clone(),
                None => Ty::Path(vec![self.w.text(node).to_string()]),
            },
            "attribute" => {
                let (Some(o), Some(a)) = (node.child_by_field_name("object"), node.child_by_field_name("attribute"))
                else {
                    return Ty::Unknown;
                };
                match attr_path(node, self.w.src) {
                    Some(p) if self.free(&p[0]) => Ty::Path(p),
                    _ => Ty::Field(Box::new(self.expr_ty(o)), self.w.text(a).to_string()),
                }
            }
            "call" => {
                let Some(f) = node.child_by_field_name("function") else { return Ty::Unknown };
                if self.w.text(f) == "super" {
                    return Ty::SelfTy;
                }
                if let Some(p) = attr_path(f, self.w.src)
                    && self.free(&p[0])
                {
                    return Ty::Call(p);
                }
                match (f.child_by_field_name("object"), f.child_by_field_name("attribute")) {
                    (Some(o), Some(a)) => Ty::MethodCall(Box::new(self.expr_ty(o)), self.w.text(a).to_string()),
                    _ => Ty::Unknown,
                }
            }
            "await" | "parenthesized_expression" => kids(node).first().map_or(Ty::Unknown, |c| self.expr_ty(*c)),
            "subscript" => match (node.child_by_field_name("value"), node.child_by_field_name("subscript")) {
                (Some(v), Some(i)) if i.kind() == "slice" => self.expr_ty(v),
                (Some(v), _) => Ty::Elem(Box::new(self.expr_ty(v))),
                _ => Ty::Unknown,
            },
            // `x or Default()`
            "boolean_operator" => node.child_by_field_name("right").map_or(Ty::Unknown, |r| self.expr_ty(r)),
            "string"
            | "integer"
            | "float"
            | "true"
            | "false"
            | "none"
            | "list"
            | "dictionary"
            | "set"
            | "tuple"
            | "list_comprehension"
            | "dictionary_comprehension"
            | "set_comprehension"
            | "concatenated_string"
            | "comparison_operator"
            | "lambda" => Ty::External,
            _ => Ty::Unknown,
        }
    }

    fn free(&self, name: &str) -> bool {
        self.w.local(name).is_none() && self.receiver.as_deref() != Some(name)
    }

    fn targets(&mut self, node: Node, ty: Ty) {
        match node.kind() {
            "identifier" => self.w.bind(self.w.text(node), ty),
            "attribute" | "subscript" => {}
            _ => {
                for c in kids(node) {
                    self.targets(c, Ty::Unknown);
                }
            }
        }
    }

    /// A name assigned anywhere in a function is local to all of it.
    fn hoist(&mut self, node: Node, globals: &mut Vec<String>) {
        for c in kids(node) {
            match c.kind() {
                "function_definition" | "class_definition" => {
                    if let Some(n) = c.child_by_field_name("name") {
                        self.w.bind(self.w.text(n), Ty::Unknown);
                    }
                    continue;
                }
                "lambda" => continue,
                "global_statement" | "nonlocal_statement" => {
                    globals.extend(kids(c).into_iter().map(|n| self.w.text(n).to_string()));
                }
                "assignment" | "augmented_assignment" | "for_statement" => {
                    if let Some(l) = c.child_by_field_name("left") {
                        self.targets(l, Ty::Unknown);
                    }
                }
                "named_expression" => {
                    if let Some(l) = c.child_by_field_name("name") {
                        self.targets(l, Ty::Unknown);
                    }
                }
                "as_pattern_target" => self.targets(c, Ty::Unknown),
                _ => {}
            }
            self.hoist(c, globals);
        }
    }

    fn params(&mut self, params: Node) {
        for p in kids(params) {
            let t = p.child_by_field_name("type");
            if let Some(t) = t {
                self.visit(t);
            }
            if let Some(v) = p.child_by_field_name("value") {
                self.visit(v);
            }
            let ty = t.map_or(Ty::Unknown, |t| self.ty(t));
            let name = p
                .child_by_field_name("name")
                .or_else(|| if p.kind() == "identifier" { Some(p) } else { kids(p).first().copied() });
            if let Some(n) = name {
                let splat = matches!(n.kind(), "list_splat_pattern" | "dictionary_splat_pattern");
                self.targets(n, if splat { Ty::External } else { ty });
            }
        }
    }

    fn function(&mut self, node: Node) {
        if let Some(p) = node.child_by_field_name("parameters") {
            self.params(p);
        }
        if let Some(r) = node.child_by_field_name("return_type") {
            self.visit(r);
        }
        if let Some(b) = node.child_by_field_name("body") {
            let mut globals = vec![];
            let params = self.w.scopes.last().cloned().unwrap_or_default();
            self.hoist(b, &mut globals);
            if let Some(scope) = self.w.scopes.last_mut() {
                scope.extend(params);
                globals.iter().for_each(|g| {
                    scope.remove(g);
                });
            }
            self.visit(b);
        }
    }

    fn names(&mut self, node: Node, kind: RefKind) {
        if self.is_receiver(node) {
            return;
        }
        if let Some(p) = attr_path(node, self.w.src) {
            if self.free(&p[0]) {
                self.w.add(RawTarget::Path(p), kind, line(node));
                return;
            }
            if p.len() == 1 {
                return;
            }
        }
        if let (Some(o), Some(a)) = (node.child_by_field_name("object"), node.child_by_field_name("attribute")) {
            self.visit(o);
            let recv = self.expr_ty(o);
            if kind == RefKind::Call || !matches!(recv, Ty::Unknown | Ty::External) {
                self.w.add(RawTarget::Member(recv, self.w.text(a).to_string()), kind, line(a));
            }
        }
    }

    fn visit(&mut self, node: Node) {
        let child = |f: &str| node.child_by_field_name(f);
        match node.kind() {
            "comment" | "global_statement" | "nonlocal_statement" => {}
            "identifier" | "attribute" => self.names(node, RefKind::Value),
            "type" => {
                for c in kids(node) {
                    match (c.kind(), self.ty(c)) {
                        ("identifier" | "attribute", _) => self.names(c, RefKind::Type),
                        ("string", Ty::Path(p)) if self.free(&p[0]) => {
                            self.w.add(RawTarget::Path(p), RefKind::Type, line(c))
                        }
                        _ => self.visit(c),
                    }
                }
            }
            "call" => {
                if let Some(f) = child("function") {
                    match f.kind() {
                        "identifier" | "attribute" => self.names(f, RefKind::Call),
                        _ => self.visit(f),
                    }
                }
                if let Some(a) = child("arguments") {
                    self.visit(a);
                }
            }
            "decorator" => {
                for c in kids(node) {
                    match c.kind() {
                        "identifier" | "attribute" => self.names(c, RefKind::Call),
                        _ => self.visit(c),
                    }
                }
            }
            "keyword_argument" => {
                if let Some(v) = child("value") {
                    self.visit(v);
                }
            }
            "keyword_pattern" => kids(node).into_iter().skip(1).for_each(|c| self.visit(c)),
            "dotted_name" => {
                let p: Vec<String> = kids(node).into_iter().map(|c| self.w.text(c).to_string()).collect();
                if p.first().is_some_and(|f| self.free(f)) {
                    self.w.add(RawTarget::Path(p), RefKind::Type, line(node));
                }
            }
            "assignment" => {
                for f in ["type", "right"] {
                    if let Some(c) = child(f) {
                        self.visit(c);
                    }
                }
                let ty = match (child("type"), child("right")) {
                    (Some(t), _) => self.ty(t),
                    (_, Some(r)) => self.expr_ty(r),
                    _ => Ty::Unknown,
                };
                let Some(l) = child("left") else { return };
                if l.kind() == "attribute" && l.child_by_field_name("object").is_some_and(|o| self.is_receiver(o)) {
                    let name = l.child_by_field_name("attribute").map_or("", |a| self.w.text(a)).to_string();
                    self.fields.push((name, ty));
                } else if l.kind() == "identifier" {
                    // Only names already known to be local; module code and
                    // `global x` keep referring to the module's name.
                    if self.w.local(self.w.text(l)).is_some() {
                        self.w.bind(self.w.text(l), ty);
                    }
                } else {
                    self.visit(l);
                }
            }
            "for_statement" => {
                if let (Some(l), Some(r)) = (child("left"), child("right")) {
                    self.visit(r);
                    let over = Ty::Elem(Box::new(self.expr_ty(r)));
                    if l.kind() == "identifier" && self.w.local(self.w.text(l)).is_some() {
                        self.w.bind(self.w.text(l), over);
                    }
                }
                for f in ["body", "alternative"] {
                    if let Some(b) = child(f) {
                        self.visit(b);
                    }
                }
            }
            "function_definition" => {
                self.w.push();
                let receiver = self.receiver.clone();
                self.function(node);
                self.receiver = receiver;
                self.w.pop();
            }
            "class_definition" => {
                self.w.push();
                if let Some(s) = child("superclasses") {
                    self.visit(s);
                }
                if let Some(b) = child("body") {
                    self.visit(b);
                }
                self.w.pop();
            }
            "lambda" => {
                self.w.push();
                if let Some(p) = child("parameters") {
                    self.params(p);
                }
                if let Some(b) = child("body") {
                    self.visit(b);
                }
                self.w.pop();
            }
            "list_comprehension" | "set_comprehension" | "dictionary_comprehension" | "generator_expression" => {
                self.w.push();
                let (clauses, rest): (Vec<Node>, Vec<Node>) =
                    kids(node).into_iter().partition(|c| matches!(c.kind(), "for_in_clause" | "if_clause"));
                for c in clauses {
                    if let Some(r) = c.child_by_field_name("right") {
                        self.visit(r);
                        let over = Ty::Elem(Box::new(self.expr_ty(r)));
                        if let Some(l) = c.child_by_field_name("left") {
                            self.targets(l, over);
                        }
                    } else {
                        self.visit(c);
                    }
                }
                rest.into_iter().for_each(|c| self.visit(c));
                self.w.pop();
            }
            "as_pattern" => {
                let parts = kids(node);
                if let Some(v) = parts.first() {
                    self.visit(*v);
                    let ty = self.expr_ty(*v);
                    if let Some(t) = parts.get(1).and_then(|t| kids(*t).first().copied()) {
                        self.targets(t, ty);
                    }
                }
            }
            "import_statement" | "import_from_statement" => {
                // Function-local imports still say what the function needs.
                self.local_uses.extend(import_bindings(node, self.w.src));
            }
            _ => {
                for c in kids(node) {
                    self.visit(c);
                }
            }
        }
    }
}
