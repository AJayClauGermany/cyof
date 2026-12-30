use super::*;
use crate::model::*;

pub fn extract(src: &str, file: &mut SourceFile, offset: u32) {
    let Some(tree) = parse(tree_sitter_css::LANGUAGE.into(), src) else {
        file.has_errors = true;
        return;
    };
    let root = tree.root_node();
    file.has_errors |= root.has_error();
    let mut cx = Cx { src, file, offset };
    if offset == 0
        && let Some(c) = kids(root).first().filter(|c| c.kind() == "comment")
    {
        cx.file.doc = Some(comment(text(*c, src)));
    }
    cx.block(root, None);
}

fn comment(t: &str) -> String {
    let t = t.trim_start_matches("/*").trim_start_matches(['*', '!']).trim_end_matches("*/");
    let lines: Vec<&str> = t.lines().map(|l| l.trim().trim_start_matches('*').trim()).collect();
    lines.join("\n").trim().to_string()
}

struct Cx<'s, 'f> {
    src: &'s str,
    file: &'f mut SourceFile,
    offset: u32,
}

impl Cx<'_, '_> {
    /// `owners` are the items the enclosing rule defines or styles.
    fn block(&mut self, node: Node, owner: Option<usize>) {
        for c in kids(node) {
            match c.kind() {
                "import_statement" => self.import(c),
                "rule_set" => {
                    let mut names = vec![];
                    if let Some(s) = child_of_kind(c, "selectors") {
                        self.selectors(s, &mut names);
                    }
                    let mut first = None;
                    for (name, at) in names {
                        let i = self.item(&name, at, c);
                        first.get_or_insert(i);
                    }
                    if let Some(b) = child_of_kind(c, "block") {
                        self.block(b, first.or(owner));
                    }
                }
                "keyframes_statement" => {
                    let name = child_of_kind(c, "keyframes_name").map_or("", |n| text(n, self.src));
                    let i = self.item(&format!("@{name}"), line(c), c);
                    self.block(c, Some(i));
                }
                "declaration" => self.declaration(c, owner),
                _ => self.block(c, owner),
            }
        }
    }

    fn import(&mut self, node: Node) {
        let raw = text(node, self.src);
        let spec = raw
            .split(['"', '\''])
            .nth(1)
            .or_else(|| raw.split_once("url(").and_then(|r| r.1.split(')').next()))
            .unwrap_or("")
            .trim();
        self.file.imports.push(Import {
            line: line(node) + self.offset,
            end_line: end_line(node) + self.offset,
            text: raw.trim_end_matches(';').to_string(),
            vis: Vis::Private,
            bindings: vec![Binding { local: String::new(), path: vec![spec.to_string(), String::new()] }],
            parent: None,
        });
    }

    fn selectors(&self, node: Node, out: &mut Vec<(String, u32)>) {
        for c in kids(node) {
            match c.kind() {
                "class_selector" => {
                    if let Some(n) = kids(c).into_iter().rfind(|n| n.kind() == "class_name") {
                        out.push((format!(".{}", text(n, self.src)), line(n)));
                    }
                }
                "id_selector" => {
                    if let Some(n) = child_of_kind(c, "id_name") {
                        out.push((format!("#{}", text(n, self.src)), line(n)));
                    }
                }
                _ => {}
            }
            self.selectors(c, out);
        }
    }

    /// Finds or creates the item for a name. A class is usually styled by many
    /// rules; it is one item, located at its first.
    fn item(&mut self, name: &str, at: u32, rule: Node) -> usize {
        if let Some(i) = self.file.items.iter().position(|i| i.name == name) {
            return i;
        }
        let at = at + self.offset;
        let mut item = Item::new(name, Kind::Style, Vis::Public, at, (end_line(rule) + self.offset).max(at));
        item.signature = name.to_string();
        self.file.items.push(item);
        self.file.items.len() - 1
    }

    fn declaration(&mut self, node: Node, owner: Option<usize>) {
        let property = child_of_kind(node, "property_name").map_or("", |p| text(p, self.src)).to_string();
        let mut refs = vec![];
        self.values(node, &mut refs);
        if matches!(property.as_str(), "animation" | "animation-name") {
            for v in kids(node).into_iter().filter(|v| v.kind() == "plain_value") {
                refs.push((format!("@{}", text(v, self.src)), line(v)));
            }
        }
        let owner = if property.starts_with("--") {
            let known = self.file.items.iter().position(|i| i.name == property);
            let i = known.unwrap_or_else(|| self.item(&property, line(node), node));
            if known.is_none() {
                self.file.items[i].signature = text(node, self.src).trim_end_matches(';').to_string();
            }
            Some(i)
        } else {
            owner
        };
        for (name, at) in refs {
            let r = RawRef {
                // Keyframe names share a syntax with keywords like `ease`.
                tentative: name.starts_with('@'),
                target: RawTarget::Style(name),
                kind: RefKind::Style,
                line: at + self.offset,
            };
            match owner {
                Some(i) => self.file.items[i].refs.push(r),
                None => self.file.refs.push(r),
            }
        }
    }

    fn values(&self, node: Node, out: &mut Vec<(String, u32)>) {
        for c in kids(node) {
            if c.kind() == "plain_value" && text(c, self.src).starts_with("--") {
                out.push((text(c, self.src).to_string(), line(c)));
            }
            self.values(c, out);
        }
    }
}
