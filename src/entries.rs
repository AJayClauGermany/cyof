//! Where a reader can start: what the project's own manifests and the
//! languages' conventions say runs first or is imported first.

use crate::lang;
use crate::model::*;
use crate::resolve::js::{Package, within};
use crate::resolve::{Resolver, Target, rust::crate_roots};
use crate::scan::{Scan, dirname, join};
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Entry {
    pub kind: &'static str,
    pub name: String,
    pub target: Target,
    /// Why this counts as an entry point.
    pub reason: String,
}

/// Display order of the kinds.
pub const KINDS: &[&str] = &[
    "chosen",
    "page",
    "binary",
    "command",
    "script",
    "package",
    "library",
    "route",
    "root",
    "example",
    "build script",
    "test",
    "bench",
];

/// Next.js file conventions under `app/`.
const NEXT_FILES: &[&str] = &["page", "layout", "route", "template", "loading", "error", "not-found", "default"];

pub fn detect(scan: &Scan, r: &Resolver) -> Vec<Entry> {
    let files = &scan.files;
    let index = |p: &str| files.binary_search_by(|f| f.path.as_str().cmp(p)).ok();
    let item = |f: usize, name: &str| files[f].children(None).find(|&i| files[f].items[i].name == name);
    let mut out: Vec<Entry> = vec![];
    let mut add = |kind, name: String, target: Target, reason: String| {
        if !out.iter().any(|e| e.target == target) {
            out.push(Entry { kind, name, target, reason });
        }
    };

    // Rust
    let rust: Vec<&str> = files.iter().filter(|f| f.lang == Lang::Rust).map(|f| f.path.as_str()).collect();
    for root in crate_roots(&|p| index(p).is_some(), &rust, &scan.manifests) {
        let Some(f) = index(&root.path) else { continue };
        let main = item(f, "main").filter(|_| root.kind != "library");
        add(root.kind, root.name, main.map_or(Target::File(f), |i| Target::Item((f, i))), root.reason);
    }

    // Web
    for (i, f) in files.iter().enumerate().filter(|(_, f)| f.page && !f.test) {
        let name = f.doc.clone().filter(|t| !t.contains("{{")).unwrap_or_else(|| f.path.clone());
        add("page", name, Target::File(i), format!("{}: HTML page", f.path));
    }
    let packages = r.js_files().packages();
    for p in packages {
        web_package(p, scan, r, &mut add);
    }
    for (path, text) in
        scan.manifests.iter().filter(|(p, _)| p.rsplit('/').next().unwrap_or("").starts_with("vite.config"))
    {
        for spec in lang::bundler_inputs(text) {
            if let Some(f) = join(dirname(path), &spec).and_then(|p| index(&p)) {
                add("root", spec, Target::File(f), format!("{path}: input"));
            }
        }
    }

    // Python
    for (path, text) in scan.manifests.iter().filter(|(p, _)| p.ends_with("pyproject.toml")) {
        let Ok(t) = text.parse::<toml::Table>() else { continue };
        let project = t.get("project");
        let poetry = t.get("tool").and_then(|t| t.get("poetry"));
        for (table, key) in [(project, "scripts"), (project, "gui-scripts"), (poetry, "scripts")] {
            for (name, spec) in table.and_then(|p| p.get(key)).and_then(|s| s.as_table()).into_iter().flatten() {
                let Some((module, func)) = spec.as_str().and_then(|s| s.split_once(':')) else { continue };
                let func = func.split(['.', '[', ' ']).next().unwrap_or(func);
                // Any Python file in the project will do as the vantage point.
                let Some(from) = files.iter().position(|f| f.lang == Lang::Python) else { continue };
                let b = Binding { local: String::new(), path: vec![module.trim().into(), func.into()] };
                if let Some(target) = r.py_entry(from, &b) {
                    add("command", name.clone(), target, format!("{path}: {key}"));
                }
            }
        }
    }
    let is_package = |dir: &str| index(join(dir, "__init__.py").unwrap_or_default().as_str()).is_some();
    let has_python_manifest = scan
        .manifests
        .keys()
        .any(|p| matches!(p.rsplit('/').next(), Some("pyproject.toml" | "setup.py" | "setup.cfg")));
    for (i, f) in files.iter().enumerate().filter(|(_, f)| f.lang == Lang::Python && !f.test) {
        let dir = dirname(&f.path);
        if f.path.ends_with("__main__.py") {
            let name = format!("python -m {}", dir.trim_start_matches("src/").replace('/', "."));
            add("command", name, Target::File(i), format!("{}: __main__ module", f.path));
        } else if let Some(line) = f.main_guard {
            add("script", f.path.clone(), Target::File(i), format!("{}:{line}: __main__ check", f.path));
        }
        if has_python_manifest && f.path.ends_with("__init__.py") && !dir.is_empty() && !is_package(dirname(dir)) {
            let name = dir.rsplit('/').next().unwrap_or(dir).to_string();
            add("library", name, Target::File(i), format!("{}: top-level package", f.path));
        }
    }

    if out.is_empty() {
        roots(files, r, &mut out);
    }
    let rank = |k: &str| KINDS.iter().position(|x| *x == k).unwrap_or(KINDS.len());
    // Bundled examples and documentation come after the project proper.
    let aside = |e: &Entry| match e.target {
        Target::File(f) | Target::Item((f, _)) => {
            files[f].path.split('/').any(|d| matches!(d, "examples" | "example" | "docs" | "fixtures"))
        }
        Target::External(_) => true,
    };
    let index = |e: &Entry| matches!(e.target, Target::File(f) if files[f].path.ends_with("index.html"));
    out.sort_by_key(|e| (aside(e), rank(e.kind), !index(e)));
    out
}

fn web_package(p: &Package, scan: &Scan, r: &Resolver, add: &mut dyn FnMut(&'static str, String, Target, String)) {
    let files = &scan.files;
    let index = |p: &str| files.binary_search_by(|f| f.path.as_str().cmp(p)).ok();
    let mut found = false;
    for (field, name, f) in r.js_files().package_entries(p) {
        found = true;
        add(if field == "bin" { "command" } else { "package" }, name, Target::File(f), format!("{}: {field}", p.path));
    }
    for (script, command) in p.json.get("scripts").and_then(Value::as_object).into_iter().flatten() {
        for word in command.as_str().unwrap_or("").split_whitespace() {
            let source = matches!(Lang::from_path(word), Some(Lang::JavaScript | Lang::TypeScript))
                && !word.contains(".config.");
            if let Some(f) = join(&p.dir, word).filter(|_| source).and_then(|w| index(&w)) {
                found = true;
                add("script", format!("npm run {script}"), Target::File(f), format!("{}: scripts.{script}", p.path));
            }
        }
    }
    let depends = |dep: &str| {
        ["dependencies", "devDependencies"].iter().any(|k| p.json.get(k).is_some_and(|d| d.get(dep).is_some()))
    };
    if depends("next") {
        for (i, f) in files.iter().enumerate().filter(|(_, f)| within(dirname(&f.path), &p.dir) && !f.test) {
            if !matches!(f.lang, Lang::JavaScript | Lang::TypeScript) {
                continue;
            }
            let rel = f.path[p.dir.len()..].trim_start_matches('/');
            let rel = rel.strip_prefix("src/").unwrap_or(rel);
            let stem = rel.rsplit('/').next().and_then(|n| n.split('.').next()).unwrap_or("");
            if (rel.starts_with("app/") && NEXT_FILES.contains(&stem)) || rel.starts_with("pages/") {
                found = true;
                let url = rel.split_once('/').map_or("", |r| r.1).rsplit_once('.').map_or("", |r| r.0);
                add("route", format!("/{url}"), Target::File(i), format!("{}: Next.js convention", f.path));
            }
        }
    }
    let has_page = files.iter().any(|f| f.lang == Lang::Html && !f.test && within(dirname(&f.path), &p.dir));
    if found || has_page {
        return;
    }
    for stem in ["index", "main", "app", "server", "cli"] {
        for dir in ["src/", ""] {
            for ext in ["ts", "tsx", "js", "jsx", "mjs", "cjs"] {
                if let Some(f) = join(&p.dir, &format!("{dir}{stem}.{ext}")).and_then(|p| index(&p)) {
                    add(
                        "root",
                        files[f].path.clone(),
                        Target::File(f),
                        format!("{}: conventional name", files[f].path),
                    );
                }
            }
        }
    }
}

/// With nothing declared anywhere: files that import but are not imported.
fn roots(files: &[SourceFile], r: &Resolver, out: &mut Vec<Entry>) {
    let links = r.links();
    let mut imported = vec![false; files.len()];
    for (f, l) in links.iter().enumerate() {
        let targets = l.imports.iter().flatten().map(|b| &b.1).chain(l.modules.iter().flatten());
        for t in targets.chain(l.items.iter().flatten().map(|l| &l.target)) {
            match t {
                Target::File(t) | Target::Item((t, _)) if *t != f => imported[*t] = true,
                _ => {}
            }
        }
    }
    let candidates: Vec<usize> = (0..files.len()).filter(|&f| !imported[f] && !files[f].test).collect();
    let importing: Vec<usize> = candidates.iter().copied().filter(|&f| !files[f].imports.is_empty()).collect();
    for f in if importing.is_empty() { candidates } else { importing } {
        out.push(Entry {
            kind: "root",
            name: files[f].path.clone(),
            target: Target::File(f),
            reason: format!("{}: nothing in the project imports it", files[f].path),
        });
    }
}
