//! JavaScript, TypeScript, HTML and CSS: everything a browser or bundler ties
//! together by path.

use super::*;
use crate::scan::{dirname, join};
use serde_json::Value;
use std::collections::HashSet;

const EXTENSIONS: &[&str] = &["ts", "tsx", "d.ts", "js", "jsx", "mjs", "cjs", "mts", "cts", "css", "html"];

pub struct Package {
    pub path: String,
    pub dir: String,
    pub json: Value,
}

struct TsConfig {
    dir: String,
    base: Option<String>,
    paths: Vec<(String, Vec<String>)>,
}

pub struct Modules {
    files: HashMap<String, usize>,
    packages: Vec<Package>,
    tsconfigs: Vec<TsConfig>,
    /// Per file, the stylesheets its imports lead to.
    styles: Vec<HashSet<usize>>,
    /// Plain scripts sharing a page's global scope with a file.
    siblings: HashMap<usize, Vec<usize>>,
}

/// JSON with comments and trailing commas, as tsconfig allows.
pub fn parse_jsonc(text: &str) -> Option<Value> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                while chars.peek().is_some_and(|c| *c != '\n') {
                    chars.next();
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            ('}' | ']', _) => {
                let kept = out.trim_end().trim_end_matches(',').len();
                out.truncate(kept);
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    serde_json::from_str(&out).ok()
}

pub fn packages(manifests: &BTreeMap<String, String>) -> Vec<Package> {
    manifests
        .iter()
        .filter(|(p, _)| p.rsplit('/').next() == Some("package.json"))
        .filter_map(|(p, t)| {
            Some(Package { path: p.clone(), dir: dirname(p).to_string(), json: serde_json::from_str(t).ok()? })
        })
        .collect()
}

impl Modules {
    pub fn new(files: &[SourceFile], by_path: &HashMap<&str, usize>, manifests: &BTreeMap<String, String>) -> Modules {
        let tsconfigs = manifests
            .iter()
            .filter(|(p, _)| p.rsplit('/').next().is_some_and(|n| n.starts_with("tsconfig") || n == "jsconfig.json"))
            .filter_map(|(p, t)| {
                let json = parse_jsonc(t)?;
                let options = json.get("compilerOptions")?;
                let base = options.get("baseUrl").and_then(Value::as_str).and_then(|b| join(dirname(p), b));
                let paths = options.get("paths").and_then(Value::as_object).into_iter().flatten();
                let paths = paths
                    .map(|(k, v)| {
                        let to = v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from);
                        (k.clone(), to.collect())
                    })
                    .collect();
                Some(TsConfig { dir: dirname(p).to_string(), base, paths })
            })
            .collect();
        let mut m = Modules {
            files: by_path.iter().map(|(p, i)| (p.to_string(), *i)).collect(),
            packages: packages(manifests),
            tsconfigs,
            styles: vec![],
            siblings: HashMap::new(),
        };
        let web = |f: usize| files[f].lang.family() == 2;
        let edges: Vec<Vec<usize>> = (0..files.len())
            .map(|f| {
                let specs = files[f].imports.iter().flat_map(|i| &i.bindings).filter_map(|b| b.path.first());
                if web(f) { specs.filter_map(|s| m.find(&files[f].path, s)).collect() } else { vec![] }
            })
            .collect();
        m.styles = (0..files.len())
            .map(|f| {
                let mut seen = HashSet::from([f]);
                let mut todo = vec![f];
                while let Some(f) = todo.pop() {
                    todo.extend(edges[f].iter().filter(|t| seen.insert(**t)));
                }
                seen.retain(|&s| files[s].lang == Lang::Css);
                seen
            })
            .collect();
        for f in (0..files.len()).filter(|&f| files[f].lang == Lang::Html) {
            let plain: Vec<usize> = edges[f]
                .iter()
                .copied()
                .filter(|&s| {
                    let s = &files[s];
                    matches!(s.lang, Lang::JavaScript | Lang::TypeScript)
                        && s.imports.is_empty()
                        && s.exports.is_empty()
                })
                .collect();
            for &s in plain.iter().chain([&f]) {
                let others = plain.iter().copied().filter(|&o| o != s);
                m.siblings.entry(s).or_default().extend(others);
            }
        }
        m
    }

    pub fn reachable_styles(&self, f: usize) -> &HashSet<usize> {
        &self.styles[f]
    }

    fn probe(&self, base: &str) -> Option<usize> {
        let get = |p: &str| self.files.get(p).copied();
        if let Some(f) = get(base) {
            return Some(f);
        }
        // `./x.js` names the output of `./x.ts`.
        for (js, ts) in
            [(".js", [".ts", ".tsx"]), (".jsx", [".tsx", ".ts"]), (".mjs", [".mts", ".ts"]), (".cjs", [".cts", ".ts"])]
        {
            if let Some(stem) = base.strip_suffix(js)
                && let Some(f) = ts.iter().find_map(|e| get(&format!("{stem}{e}")))
            {
                return Some(f);
            }
        }
        let index = join(base, "index").unwrap_or_default();
        let ext = |stem: &str| EXTENSIONS.iter().find_map(|e| get(&format!("{stem}.{e}")));
        (!base.is_empty()).then(|| ext(base)).flatten().or_else(|| ext(&index))
    }

    /// The file an import specifier leads to, if it is in the project.
    pub fn find(&self, from: &str, spec: &str) -> Option<usize> {
        let spec = spec.split(['?', '#']).next().filter(|s| !s.is_empty()).unwrap_or(spec);
        let dir = dirname(from);
        if spec.contains("://") || spec.starts_with("//") || spec.is_empty() {
            return None;
        }
        if spec.starts_with('.') {
            return self.probe(&join(dir, spec)?);
        }
        if let Some(rooted) = spec.strip_prefix('/') {
            // Served from the page's folder, its package, or `public/`.
            let package = self.nearest(dir).map_or("", |p| &p.dir);
            return [dir, package, &format!("{package}/public"), ""].iter().find_map(|d| self.probe(&join(d, rooted)?));
        }
        if (from.ends_with(".html") || from.ends_with(".htm") || from.ends_with(".css"))
            && let Some(f) = join(dir, spec).and_then(|p| self.probe(&p))
        {
            return Some(f);
        }
        self.alias(dir, spec).or_else(|| self.workspace(spec))
    }

    fn nearest(&self, dir: &str) -> Option<&Package> {
        self.packages.iter().filter(|p| within(dir, &p.dir)).max_by_key(|p| p.dir.len())
    }

    fn alias(&self, dir: &str, spec: &str) -> Option<usize> {
        let mut configs: Vec<&TsConfig> = self.tsconfigs.iter().filter(|c| within(dir, &c.dir)).collect();
        configs.sort_by_key(|c| std::cmp::Reverse(c.dir.len()));
        for c in configs {
            let base = c.base.as_deref().unwrap_or(&c.dir);
            for (pattern, targets) in &c.paths {
                let rest = match pattern.split_once('*') {
                    Some((a, b)) => spec.strip_prefix(a).and_then(|r| r.strip_suffix(b)),
                    None => (spec == pattern).then_some(""),
                };
                let Some(rest) = rest else { continue };
                let hit = targets.iter().find_map(|t| self.probe(&join(base, &t.replacen('*', rest, 1))?));
                if hit.is_some() {
                    return hit;
                }
            }
            if let Some(f) = c.base.as_ref().and_then(|b| self.probe(&join(b, spec)?)) {
                return Some(f);
            }
        }
        None
    }

    /// Packages of the same monorepo import each other by name.
    fn workspace(&self, spec: &str) -> Option<usize> {
        self.packages.iter().find_map(|p| {
            let name = p.json.get("name")?.as_str()?;
            let rest = spec.strip_prefix(name)?;
            if rest.is_empty() {
                return self
                    .package_entries(p)
                    .into_iter()
                    .next()
                    .map(|e| e.2)
                    .or_else(|| self.probe(&p.dir).or_else(|| self.probe(&join(&p.dir, "src")?)));
            }
            let rest = rest.strip_prefix('/')?;
            self.probe(&join(&p.dir, rest)?).or_else(|| self.probe(&join(&p.dir, &format!("src/{rest}"))?))
        })
    }

    pub fn packages(&self) -> &[Package] {
        &self.packages
    }

    /// Files `package.json` names as ways in, as (field, name, file). Each
    /// export and command counts once, however many builds it has.
    pub fn package_entries(&self, p: &Package) -> Vec<(&'static str, String, usize)> {
        let package = p.json.get("name").and_then(Value::as_str).unwrap_or(&p.dir);
        let mut named: Vec<(&'static str, String, &Value)> = vec![];
        let mut field = |key: &'static str, sub: &dyn Fn(&str) -> Option<String>| match p.json.get(key) {
            Some(Value::Object(o)) if o.keys().any(|k| sub(k).is_some()) => {
                named.extend(o.iter().filter_map(|(k, v)| Some((key, sub(k)?, v))))
            }
            Some(v) => named.push((key, package.to_string(), v)),
            None => {}
        };
        field("source", &|_| None);
        field("bin", &|k| Some(k.to_string()));
        field("exports", &|k| k.strip_prefix('.').map(|k| format!("{package}{k}")));
        for key in ["module", "main", "browser", "types"] {
            field(key, &|_| None);
        }
        let mut out: Vec<(&'static str, String, usize)> = vec![];
        for (key, name, v) in named {
            let mut paths = vec![];
            strings(v, &mut paths);
            // Type declarations only when there is nothing else.
            paths.sort_by_key(|p| p.contains(".d."));
            if let Some(f) = paths.into_iter().find_map(|path| self.built_from(&p.dir, path))
                && !out.iter().any(|o| o.2 == f || (o.1 == name && key != "bin"))
            {
                out.push((key, name, f));
            }
        }
        out
    }

    /// Manifests usually name build output; find the source it came from.
    fn built_from(&self, dir: &str, path: &str) -> Option<usize> {
        let path = path.trim_start_matches("./");
        if let Some(f) = join(dir, path).and_then(|p| self.probe(&p)) {
            return Some(f);
        }
        let (out_dir, rest) = path.split_once('/')?;
        if !matches!(out_dir, "dist" | "build" | "lib" | "out" | "esm" | "cjs" | "es") {
            return None;
        }
        let stem = rest.trim_end_matches(".d.ts").trim_end_matches(".map");
        let stem = stem.rsplit_once('.').filter(|s| EXTENSIONS.contains(&s.1)).map_or(stem, |s| s.0);
        [format!("src/{stem}"), stem.to_string()].iter().find_map(|s| self.probe(&join(dir, s)?))
    }
}

fn strings<'v>(v: &'v Value, out: &mut Vec<&'v str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Object(o) => o.values().for_each(|v| strings(v, out)),
        Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
        _ => {}
    }
}

pub fn within(dir: &str, parent: &str) -> bool {
    parent.is_empty() || dir == parent || dir.strip_prefix(parent).is_some_and(|r| r.starts_with('/'))
}

impl<'p> Resolver<'p> {
    pub(super) fn js_module(&self, from: usize, spec: &str) -> Option<Target> {
        (!spec.is_empty()).then(|| {
            self.js.find(&self.files[from].path, spec).map_or(Target::External(spec.to_string()), Target::File)
        })
    }

    pub fn js_files(&self) -> &Modules {
        &self.js
    }

    pub(super) fn js_import(&self, from: usize, b: &Binding, depth: u8) -> Option<Target> {
        let depth = depth.checked_sub(1)?;
        let (spec, name) = (b.path.first()?, b.path.get(1).map_or("", String::as_str));
        match self.js_module(from, spec)? {
            Target::File(f) if matches!(name, "" | "*") => Some(Target::File(f)),
            Target::File(f) => Some(self.exported(f, name, depth).unwrap_or(Target::File(f))),
            Target::External(spec) => Some(Target::External(match name {
                "" | "*" | "default" => spec,
                n => format!("{spec}: {n}"),
            })),
            t => Some(t),
        }
    }

    /// What `name` means to a module importing it from `f`.
    fn exported(&self, f: usize, name: &str, depth: u8) -> Option<Target> {
        let depth = depth.checked_sub(1)?;
        let file = &self.files[f];
        if file.lang == Lang::Css {
            let i = file.items.iter().position(|i| i.name.strip_prefix('.') == Some(name))?;
            return Some(Target::Item((f, i)));
        }
        let mut stars = vec![];
        for e in &file.exports {
            match e {
                Export::Local { name: n, local } if n == name => {
                    if let Some(t) = self.js_name(f, local, RefKind::Value, depth) {
                        return Some(t);
                    }
                }
                Export::From { name: n, spec, source } if n == name => {
                    let b = Binding { local: String::new(), path: vec![spec.clone(), source.clone()] };
                    return self.js_import(f, &b, depth);
                }
                Export::Star { spec } => stars.push(spec),
                _ => {}
            }
        }
        if name == "default" {
            return None;
        }
        stars.into_iter().find_map(|spec| match self.js_module(f, spec)? {
            Target::File(t) => self.exported(t, name, depth),
            _ => None,
        })
    }

    /// A top-level name, as seen from inside `f`.
    fn js_name(&self, f: usize, name: &str, kind: RefKind, depth: u8) -> Option<Target> {
        let depth = depth.checked_sub(1)?;
        let file = &self.files[f];
        let mut own = file.children(None).filter(|&i| file.items[i].name == name && file.items[i].kind != Kind::Style);
        let first = own.next();
        let best = first.filter(|&i| kind != RefKind::Type || file.items[i].kind.is_type());
        if let Some(i) = best.or_else(|| own.next()).or(first) {
            return Some(Target::Item((f, i)));
        }
        let bound = file.imports.iter().flat_map(|i| &i.bindings).find(|b| b.local == name);
        if let Some(b) = bound {
            return self.js_import(f, b, depth);
        }
        self.js.siblings.get(&f)?.iter().find_map(|&s| {
            let file = &self.files[s];
            let i = file.children(None).find(|&i| file.items[i].name == name)?;
            Some(Target::Item((s, i)))
        })
    }

    pub(super) fn js_path(&self, f: usize, p: &[String], kind: RefKind, depth: u8) -> Option<Target> {
        let first_kind = if p.len() > 1 { RefKind::Value } else { kind };
        let mut target = self.js_name(f, p.first()?, first_kind, depth)?;
        let mut n = 1;
        while let (Target::File(t), Some(seg)) = (&target, p.get(n)) {
            match self.exported(*t, seg, depth) {
                Some(next) => target = next,
                None => return Some(target),
            }
            n += 1;
        }
        Some(match target {
            Target::Item(id) => Target::Item(self.descend(id, &p[n.min(p.len())..], depth)),
            Target::External(e) if n < p.len() && !e.contains(": ") => Target::External(format!("{e}: {}", p[n])),
            t => t,
        })
    }
}
