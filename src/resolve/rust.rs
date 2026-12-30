use super::*;
use crate::scan::{dirname, join};
use std::collections::HashSet;

const PRIMITIVES: &[&str] = &[
    "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    "f32", "f64",
];

struct Mod<'p> {
    file: usize,
    /// The inline `mod x { }` item, or `None` for a whole file.
    item: Option<usize>,
    parent: Option<usize>,
    root: usize,
    children: HashMap<&'p str, usize>,
    items: HashMap<&'p str, Vec<usize>>,
    uses: HashMap<&'p str, Vec<&'p [String]>>,
    globs: Vec<&'p [String]>,
}

pub struct Modules<'p> {
    mods: Vec<Mod<'p>>,
    /// First module each file (or inline module) became.
    of: HashMap<(usize, Option<usize>), usize>,
    /// Library crates by the name code refers to them with.
    crates: HashMap<String, usize>,
    /// `mod x;` items and the file each stands for.
    declared: HashMap<Id, usize>,
}

/// A build target: its root file and, for libraries, its crate name.
pub struct CrateRoot {
    pub path: String,
    pub kind: &'static str,
    pub name: String,
    pub reason: String,
}

/// Every target Cargo would build from these manifests.
pub fn crate_roots(has: &dyn Fn(&str) -> bool, all: &[&str], manifests: &BTreeMap<String, String>) -> Vec<CrateRoot> {
    let mut out: Vec<CrateRoot> = vec![];
    for (path, text) in manifests.iter().filter(|(p, _)| p.rsplit('/').next() == Some("Cargo.toml")) {
        let Ok(t) = text.parse::<toml::Table>() else { continue };
        let Some(package) = t.get("package").and_then(|p| p.get("name")).and_then(|n| n.as_str()) else { continue };
        let dir = dirname(path);
        let at = |p: &str| join(dir, p).filter(|p| has(p));
        let str_of =
            |v: Option<&toml::Value>, k: &str| v.and_then(|l| l.get(k)).and_then(|p| p.as_str()).map(String::from);
        let mut add = |p: Option<String>, kind, name: String, reason: String| {
            if let Some(path) = p
                && !out.iter().any(|r| r.path == path)
            {
                out.push(CrateRoot { path, kind, name, reason });
            }
        };
        let lib = t.get("lib");
        let lib_path = str_of(lib, "path");
        let reason = if lib_path.is_some() { "[lib] path" } else { "Cargo convention" };
        add(
            at(lib_path.as_deref().unwrap_or("src/lib.rs")),
            "library",
            str_of(lib, "name").unwrap_or(package.to_string()).replace('-', "_"),
            format!("{path}: {reason}"),
        );
        for (section, kind, folder) in [
            ("bin", "binary", "src/bin"),
            ("example", "example", "examples"),
            ("test", "test", "tests"),
            ("bench", "bench", "benches"),
        ] {
            for b in t.get(section).and_then(|b| b.as_array()).into_iter().flatten() {
                let name = str_of(Some(b), "name").unwrap_or_default();
                let p = str_of(Some(b), "path").and_then(|p| at(&p)).or_else(|| {
                    let main = (section == "bin" && name == package).then(|| at("src/main.rs")).flatten();
                    main.or_else(|| at(&format!("{folder}/{name}.rs")))
                        .or_else(|| at(&format!("{folder}/{name}/main.rs")))
                });
                add(p, kind, name, format!("{path}: [[{section}]]"));
            }
            if section == "bin" {
                add(at("src/main.rs"), "binary", package.to_string(), format!("{path}: Cargo convention"));
            }
            let auto = format!("auto{}", if section == "bench" { "benches".into() } else { format!("{section}s") });
            if t.get("package").and_then(|p| p.get(&auto)).and_then(|a| a.as_bool()) == Some(false) {
                continue;
            }
            let Some(prefix) = join(dir, folder) else { continue };
            for p in all {
                let Some(rest) = p.strip_prefix(&prefix).and_then(|r| r.strip_prefix('/')) else { continue };
                let name = match rest.split_once('/') {
                    None => rest.strip_suffix(".rs"),
                    Some((d, "main.rs")) => Some(d),
                    _ => None,
                };
                if let Some(n) = name {
                    add(Some(p.to_string()), kind, n.to_string(), format!("{path}: Cargo convention"));
                }
            }
        }
        let build = t.get("package").and_then(|p| p.get("build")).and_then(|b| b.as_str()).unwrap_or("build.rs");
        add(at(build), "build script", package.to_string(), format!("{path}: build script"));
    }
    out
}

impl<'p> Modules<'p> {
    pub fn new(
        files: &'p [SourceFile],
        by_path: &HashMap<&str, usize>,
        manifests: &BTreeMap<String, String>,
    ) -> Modules<'p> {
        let mut m = Modules { mods: vec![], of: HashMap::new(), crates: HashMap::new(), declared: HashMap::new() };
        let all: Vec<&str> = files.iter().filter(|f| f.lang == Lang::Rust).map(|f| f.path.as_str()).collect();
        let roots = crate_roots(&|p| by_path.contains_key(p), &all, manifests);
        // Libraries first, so a file shared with a binary belongs to the library.
        for lib in [true, false] {
            for r in roots.iter().filter(|r| (r.kind == "library") == lib) {
                let Some(&f) = by_path.get(r.path.as_str()) else { continue };
                let id = m.load(files, by_path, f, None, None, dirname(&r.path).to_string());
                if lib {
                    m.crates.insert(r.name.clone(), id);
                }
            }
        }
        // Loose files, and files no `mod` leads to. Parents before children.
        let mut rest: Vec<usize> =
            (0..files.len()).filter(|f| files[*f].lang == Lang::Rust && !m.of.contains_key(&(*f, None))).collect();
        rest.sort_by_key(|&f| (files[f].path.matches('/').count(), !is_root_name(&files[f].path), f));
        for f in rest {
            if !m.of.contains_key(&(f, None)) {
                let dir = child_dir(&files[f].path);
                m.load(files, by_path, f, None, None, dir);
            }
        }
        m
    }

    fn load(
        &mut self,
        files: &'p [SourceFile],
        by_path: &HashMap<&str, usize>,
        f: usize,
        item: Option<usize>,
        parent: Option<usize>,
        dir: String,
    ) -> usize {
        let file = &files[f];
        let id = self.mods.len();
        let mut this = Mod {
            file: f,
            item,
            parent,
            root: parent.map_or(id, |p| self.mods[p].root),
            children: HashMap::new(),
            items: HashMap::new(),
            uses: HashMap::new(),
            globs: vec![],
        };
        for i in file.children(item) {
            if file.items[i].kind != Kind::Impl {
                this.items.entry(&file.items[i].name).or_default().push(i);
            }
        }
        for import in file.imports.iter().filter(|i| i.parent == item) {
            for b in &import.bindings {
                if b.local == "*" {
                    this.globs.push(&b.path);
                } else {
                    this.uses.entry(&b.local).or_default().push(&b.path);
                }
            }
        }
        self.mods.push(this);
        self.of.entry((f, item)).or_insert(id);
        for i in file.children(item).filter(|&i| file.items[i].kind == Kind::Module) {
            let it = &file.items[i];
            let sub = format!("{dir}/{}", it.name);
            let child = match &it.mod_file {
                None => Some(self.load(files, by_path, f, Some(i), Some(id), sub)),
                Some(explicit) => {
                    let found = if explicit.is_empty() {
                        [format!("{sub}.rs"), format!("{sub}/mod.rs")]
                            .iter()
                            .find_map(|p| by_path.get(p.trim_start_matches('/')).copied())
                    } else {
                        join(dirname(&file.path), explicit).and_then(|p| by_path.get(p.as_str()).copied())
                    };
                    found.filter(|&t| !self.is_ancestor(id, t)).map(|t| {
                        self.declared.insert((f, i), t);
                        let dir = if files[t].path.ends_with("/mod.rs") || !explicit.is_empty() {
                            dirname(&files[t].path).to_string()
                        } else {
                            sub
                        };
                        self.load(files, by_path, t, None, Some(id), dir)
                    })
                }
            };
            if let Some(c) = child {
                self.mods[id].children.insert(&it.name, c);
            }
        }
        id
    }

    /// Guards against `#[path]` cycles.
    fn is_ancestor(&self, mut m: usize, file: usize) -> bool {
        loop {
            if self.mods[m].file == file {
                return true;
            }
            match self.mods[m].parent {
                Some(p) => m = p,
                None => return false,
            }
        }
    }

    pub fn declared(&self, f: usize, i: usize) -> Option<usize> {
        self.declared.get(&(f, i)).copied()
    }
}

fn is_root_name(path: &str) -> bool {
    matches!(path.rsplit('/').next(), Some("lib.rs" | "main.rs" | "mod.rs"))
}

fn child_dir(path: &str) -> String {
    if is_root_name(path) { dirname(path).to_string() } else { path.strip_suffix(".rs").unwrap_or(path).to_string() }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Entity {
    Mod(usize),
    Item(Id),
}

enum Found {
    Entity(Entity),
    External(Vec<String>),
}

#[derive(Clone, Copy, PartialEq)]
enum Want {
    /// Something with names inside it.
    Scope,
    Ref(RefKind),
}

type Visited = HashSet<(usize, String)>;

impl<'p> Resolver<'p> {
    fn rust_mod(&self, ctx: Ctx) -> Option<usize> {
        let items = &self.files[ctx.file].items;
        let mut at = ctx.item;
        while let Some(i) = at {
            if items[i].kind == Kind::Module
                && let Some(m) = self.rust.of.get(&(ctx.file, Some(i)))
            {
                return Some(*m);
            }
            at = items[i].parent;
        }
        self.rust.of.get(&(ctx.file, None)).copied()
    }

    pub(super) fn rust_import(&self, ctx: Ctx, b: &Binding) -> Option<Target> {
        let m = self.rust_mod(ctx)?;
        let kind = if b.local == "*" { Want::Scope } else { Want::Ref(RefKind::Value) };
        let name = b.path.last().cloned().unwrap_or_default();
        let visited = &mut Visited::from([(m, if b.path.len() == 1 { name } else { String::new() })]);
        match self.walk(m, &b.path, kind, visited, DEPTH) {
            Some(f) => Some(self.target(f)),
            None => Some(Target::External(b.path.join("::"))),
        }
    }

    pub(super) fn rust_path(&self, ctx: Ctx, p: &[String], kind: RefKind, depth: u8) -> Option<Target> {
        let m = self.rust_mod(ctx)?;
        let visited = &mut Visited::new();
        let want = |more: bool| if more { Want::Scope } else { Want::Ref(kind) };
        // `use` inside the function body comes first.
        let locals = ctx.item.map_or(&[][..], |i| &self.files[ctx.file].items[i].local_uses);
        for b in locals {
            let full: Vec<String> = if b.local == p[0] {
                b.path.iter().chain(&p[1..]).cloned().collect()
            } else if b.local == "*" {
                match self.walk(m, &b.path, Want::Scope, &mut Visited::new(), depth) {
                    Some(Found::Entity(Entity::Mod(_))) => {}
                    Some(Found::Entity(Entity::Item(id))) if self.has_variant(id, &p[0]) => {}
                    _ => continue,
                }
                b.path.iter().chain(p).cloned().collect()
            } else {
                continue;
            };
            match self.walk(m, &full, want(false), visited, depth) {
                Some(Found::External(_)) if b.local == "*" => {}
                Some(f) => return Some(self.target(f)),
                None => {}
            }
            visited.clear();
        }
        self.walk(m, p, want(false), visited, depth).map(|f| self.target(f))
    }

    fn has_variant(&self, id: Id, name: &str) -> bool {
        self.item(id).kind == Kind::Enum && self.item(id).fields.iter().any(|v| v.0 == name)
    }

    fn target(&self, f: Found) -> Target {
        match f {
            Found::External(p) => Target::External(p.join("::")),
            Found::Entity(Entity::Item(id)) => Target::Item(id),
            Found::Entity(Entity::Mod(m)) => {
                let m = &self.rust.mods[m];
                m.item.map_or(Target::File(m.file), |i| Target::Item((m.file, i)))
            }
        }
    }

    fn walk(&self, m: usize, p: &[String], want: Want, visited: &mut Visited, depth: u8) -> Option<Found> {
        let depth = depth.checked_sub(1)?;
        let mods = &self.rust.mods;
        let mut at = m;
        let mut n = 0;
        while let Some(s) = p.get(n) {
            match s.as_str() {
                "crate" | "$crate" => at = mods[at].root,
                "self" => {}
                "super" => at = mods[at].parent?,
                _ => break,
            }
            n += 1;
        }
        let anchored = n > 0;
        let Some(first) = p.get(n) else { return Some(Found::Entity(Entity::Mod(at))) };
        let step = |i: usize| if i + 1 < p.len() { Want::Scope } else { want };
        let mut here = match self.lookup(at, first, step(n), visited, depth) {
            Some(Found::External(mut e)) => {
                e.extend_from_slice(&p[n + 1..]);
                return Some(Found::External(e));
            }
            Some(Found::Entity(e)) => e,
            None if anchored => return None,
            None => {
                if let Some(&c) = self.rust.crates.get(first) {
                    Entity::Mod(c)
                } else if p.len() > 1
                    && first.starts_with(|c: char| c.is_lowercase())
                    && !PRIMITIVES.contains(&first.as_str())
                {
                    return Some(Found::External(p.to_vec()));
                } else {
                    return None;
                }
            }
        };
        for i in n + 1..p.len() {
            here = match here {
                Entity::Mod(m) => match self.lookup(m, &p[i], step(i), &mut Visited::new(), depth)? {
                    Found::Entity(e) => e,
                    Found::External(mut e) => {
                        e.extend_from_slice(&p[i + 1..]);
                        return Some(Found::External(e));
                    }
                },
                // Variants and unknown members resolve to the type itself.
                Entity::Item(id) => {
                    let owner = match self.value_type(id, depth) {
                        Eval::Item(t) => t,
                        _ => id,
                    };
                    return Some(Found::Entity(Entity::Item(self.member(owner, &p[i], depth).unwrap_or(id))));
                }
            };
        }
        Some(Found::Entity(here))
    }

    fn lookup(&self, m: usize, name: &str, want: Want, visited: &mut Visited, depth: u8) -> Option<Found> {
        let depth = depth.checked_sub(1)?;
        let this = &self.rust.mods[m];
        let mut options: Vec<Entity> = vec![];
        for &i in this.items.get(name).into_iter().flatten() {
            options.push(match this.children.get(name) {
                Some(&c) if self.files[this.file].items[i].kind == Kind::Module => Entity::Mod(c),
                _ => Entity::Item((this.file, i)),
            });
        }
        let good = |e: &Entity| {
            let kind = match e {
                Entity::Mod(_) => Kind::Module,
                Entity::Item(id) => self.item(*id).kind,
            };
            match want {
                Want::Scope => kind == Kind::Module || kind.is_type(),
                Want::Ref(RefKind::Macro) => kind == Kind::Macro,
                Want::Ref(RefKind::Type) => kind.is_type(),
                Want::Ref(_) => !matches!(kind, Kind::Module | Kind::Macro),
            }
        };
        if let Some(e) = options.iter().find(|e| good(e)) {
            return Some(Found::Entity(*e));
        }
        let mut external = None;
        if visited.insert((m, name.to_string())) {
            for path in this.uses.get(name).into_iter().flatten() {
                match self.walk(m, path, want, visited, depth) {
                    Some(Found::Entity(e)) if good(&e) => return Some(Found::Entity(e)),
                    Some(Found::Entity(e)) => options.push(e),
                    Some(Found::External(e)) => external = Some(e),
                    None => external = Some(path.to_vec()),
                }
            }
            if options.is_empty() && external.is_none() {
                for path in &this.globs {
                    // Globs bring in names, never crates: only follow known modules.
                    match self.walk(m, path, Want::Scope, visited, depth) {
                        Some(Found::Entity(Entity::Mod(g))) => {
                            if let Some(f) = self.lookup(g, name, want, visited, depth) {
                                return Some(f);
                            }
                        }
                        Some(Found::Entity(Entity::Item(id))) if self.has_variant(id, name) => {
                            return Some(Found::Entity(Entity::Item(id)));
                        }
                        _ => {}
                    }
                }
            }
        }
        if want == Want::Ref(RefKind::Macro) && options.is_empty() && external.is_none() {
            // `macro_rules!` is scoped by text order, not by module path.
            let root = this.root;
            let mac = self.rust.mods.iter().filter(|x| x.root == root).find_map(|x| {
                let i = x.items.get(name)?.iter().find(|&&i| self.files[x.file].items[i].kind == Kind::Macro)?;
                Some((x.file, *i))
            });
            return mac.map(|id| Found::Entity(Entity::Item(id)));
        }
        options.first().map(|e| Found::Entity(*e)).or(external.map(Found::External))
    }
}
