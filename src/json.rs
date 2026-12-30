//! The same graph as the page, for other tools.

use crate::graph::Project;
use crate::resolve::{Link, Target};
use serde_json::{Value, json};

pub fn render(p: &Project) -> Value {
    let target = |t: &Target| match t {
        Target::External(name) => json!({ "external": name }),
        t => json!({ "id": p.anchor(t) }),
    };
    let link = |l: &Link| {
        let mut v = target(&l.target);
        v["kind"] = json!(l.kind);
        v["line"] = json!(l.line);
        v["count"] = json!(l.count);
        v["certain"] = json!(l.certain);
        v
    };
    let files: Vec<Value> = p
        .files
        .iter()
        .enumerate()
        .map(|(f, file)| {
            let links = &p.links[f];
            let items: Vec<Value> = file
                .items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    json!({
                        "id": p.anchors[f][i],
                        "name": item.name,
                        "kind": item.kind.label(),
                        "visibility": item.vis,
                        "test": item.test,
                        "start": item.line,
                        "end": item.end_line,
                        "parent": item.parent.map(|x| &p.anchors[f][x]),
                        "signature": item.signature,
                        "doc": item.doc,
                        "uses": links.items[i].iter().map(link).collect::<Vec<_>>(),
                    })
                })
                .collect();
            let imports: Vec<Value> = file
                .imports
                .iter()
                .zip(&links.imports)
                .map(|(i, l)| {
                    json!({
                        "start": i.line,
                        "end": i.end_line,
                        "text": i.text,
                        "visibility": i.vis,
                        "names": l.iter().map(|(name, t)| {
                            let mut v = target(t);
                            v["name"] = json!(name);
                            v
                        }).collect::<Vec<_>>(),
                    })
                })
                .collect();
            json!({
                "id": file.path,
                "language": file.lang,
                "lines": file.lines,
                "test": file.test,
                "doc": file.doc,
                "sections": file.segments(),
                "imports": imports,
                "imported_by": p.imported_by[f].iter().map(|&x| &p.files[x].path).collect::<Vec<_>>(),
                "uses": links.file.iter().map(link).collect::<Vec<_>>(),
                "items": items,
            })
        })
        .collect();
    let entries: Vec<Value> = p
        .entries
        .iter()
        .map(|e| json!({ "id": p.anchor(&e.target), "kind": e.kind, "name": e.name, "reason": e.reason }))
        .collect();
    json!({ "version": 1, "title": p.title, "entries": entries, "files": files })
}
