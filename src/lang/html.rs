use super::*;
use crate::model::*;

pub fn extract(src: &str, file: &mut SourceFile) {
    let Some(tree) = parse(tree_sitter_html::LANGUAGE.into(), src) else { return };
    // Real-world HTML is forgiving; parse errors here are not worth a warning.
    let head = src.to_ascii_lowercase();
    file.page = (head.contains("<html") || head.contains("<!doctype")) && !src.contains("{%");
    element(tree.root_node(), src, file);
}

fn attributes<'s>(tag: Node, src: &'s str) -> Vec<(&'s str, &'s str, u32)> {
    kids(tag)
        .into_iter()
        .filter(|a| a.kind() == "attribute")
        .map(|a| {
            let name = child_of_kind(a, "attribute_name").map_or("", |n| text(n, src));
            let value = child_of_kind(a, "attribute_value")
                .or_else(|| {
                    child_of_kind(a, "quoted_attribute_value").and_then(|q| child_of_kind(q, "attribute_value"))
                })
                .map_or("", |v| text(v, src));
            (name, value, line(a))
        })
        .collect()
}

fn element(node: Node, src: &str, file: &mut SourceFile) {
    if matches!(node.kind(), "start_tag" | "self_closing_tag") {
        tag(node, src, file);
        return;
    }
    if matches!(node.kind(), "script_element" | "style_element") {
        inline(node, src, file);
    }
    if node.kind() == "element" && file.doc.is_none() {
        let title = child_of_kind(node, "start_tag").is_some_and(|t| text(t, src).starts_with("<title"));
        if title && let Some(t) = child_of_kind(node, "text") {
            file.doc = Some(text(t, src).trim().to_string());
        }
    }
    for c in kids(node) {
        element(c, src, file);
    }
}

fn inline(node: Node, src: &str, file: &mut SourceFile) {
    let Some(raw) = child_of_kind(node, "raw_text") else { return };
    let attrs = child_of_kind(node, "start_tag").map(|t| attributes(t, src)).unwrap_or_default();
    let offset = raw.start_position().row as u32;
    if node.kind() == "style_element" {
        css::extract(text(raw, src), file, offset);
        return;
    }
    // JSON, templates and import maps are data, not code.
    let kind = attrs.iter().find(|a| a.0 == "type").map_or("", |a| a.1);
    if matches!(kind, "" | "module" | "text/javascript" | "application/javascript") {
        js::extract(text(raw, src), file, offset);
    }
}

fn tag(node: Node, src: &str, file: &mut SourceFile) {
    let name = child_of_kind(node, "tag_name").map_or("", |n| text(n, src)).to_ascii_lowercase();
    let attrs = attributes(node, src);
    let get = |k: &str| attrs.iter().find(|a| a.0.eq_ignore_ascii_case(k)).map(|a| a.1);
    let spec = match name.as_str() {
        "script" => get("src"),
        "link" if get("rel").is_some_and(|r| r.contains("stylesheet") || r.contains("modulepreload")) => get("href"),
        _ => None,
    };
    if let Some(spec) = spec {
        file.imports.push(Import {
            line: line(node),
            end_line: end_line(node),
            text: text(node, src).to_string(),
            vis: Vis::Private,
            bindings: vec![Binding { local: String::new(), path: vec![spec.to_string(), String::new()] }],
            parent: None,
        });
    }
    if matches!(name.as_str(), "a" | "iframe" | "form") {
        let page = get("href").or(get("src")).or(get("action")).unwrap_or("");
        let page = page.split(['#', '?']).next().unwrap_or("");
        if !page.is_empty() && !page.contains(':') {
            file.refs.push(RawRef {
                target: RawTarget::File(page.to_string()),
                kind: RefKind::Value,
                line: line(node),
                tentative: true,
            });
        }
    }
    for (key, value, at) in attrs {
        let key = key.to_ascii_lowercase();
        let mut style = |name: String| {
            let target = RawTarget::Style(name);
            // Ids mostly exist for scripts and anchors, not for styling.
            file.refs.push(RawRef { target, kind: RefKind::Style, line: at, tentative: true });
        };
        match key.as_str() {
            "class" => value.split_whitespace().for_each(|c| style(format!(".{c}"))),
            "id" => style(format!("#{value}")),
            _ if key.starts_with("on") => {
                let before = file.refs.len();
                js::extract(value, file, 0);
                file.refs[before..].iter_mut().for_each(|r| r.line += at - 1);
            }
            _ => {}
        }
    }
}
