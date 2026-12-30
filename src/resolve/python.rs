use super::*;
use crate::scan::dirname;

pub struct Modules {
    /// Dotted module name → file.
    names: HashMap<String, usize>,
    /// Package-less folders: their scripts import each other directly.
    folders: HashMap<(String, String), usize>,
}

impl Modules {
    pub fn new(files: &[SourceFile], manifests: &BTreeMap<String, String>) -> Modules {
        let mut roots: Vec<String> = vec![String::new(), "src".into()];
        for p in manifests
            .keys()
            .filter(|p| p.ends_with("pyproject.toml") || p.ends_with("setup.py") || p.ends_with("setup.cfg"))
        {
            let dir = dirname(p);
            roots.push(dir.to_string());
            roots.push(format!("{dir}/src").trim_start_matches('/').to_string());
        }
        let mut m = Modules { names: HashMap::new(), folders: HashMap::new() };
        let py = || files.iter().enumerate().filter(|(_, f)| f.lang == Lang::Python);
        let packages: Vec<&str> =
            py().filter(|(_, f)| f.path.ends_with("__init__.py")).map(|(_, f)| dirname(&f.path)).collect();
        for (i, f) in py() {
            let stem = f.path.trim_end_matches(".pyi").trim_end_matches(".py");
            let stem = if stem == "__init__" { "" } else { stem.strip_suffix("/__init__").unwrap_or(stem) };
            // The folder above the outermost package is where imports start.
            let mut top = dirname(&f.path);
            while packages.contains(&top) && !top.is_empty() {
                top = dirname(top);
            }
            for r in roots.iter().map(String::as_str).chain([top]) {
                let rel =
                    if r.is_empty() { Some(stem) } else { stem.strip_prefix(r).and_then(|s| s.strip_prefix('/')) };
                if let Some(rel) = rel.filter(|r| !r.is_empty()) {
                    m.names.entry(rel.replace('/', ".")).or_insert(i);
                }
            }
            if !packages.contains(&dirname(&f.path)) {
                let name = stem.rsplit('/').next().unwrap_or(stem);
                m.folders.insert((dirname(&f.path).to_string(), name.to_string()), i);
            }
        }
        m
    }

    /// `from` is needed for relative names and script folders.
    pub fn find(&self, files: &[SourceFile], from: usize, name: &str) -> Option<usize> {
        let path = &files[from].path;
        let dots = name.len() - name.trim_start_matches('.').len();
        if dots == 0 {
            if let Some(f) = self.folders.get(&(dirname(path).to_string(), name.to_string())) {
                return Some(*f);
            }
            return self.names.get(name).copied();
        }
        let mut dir = dirname(path);
        for _ in 1..dots {
            dir = dirname(dir);
        }
        let rest = name[dots..].replace('.', "/");
        let base =
            if rest.is_empty() { dir.to_string() } else { format!("{dir}/{rest}").trim_start_matches('/').to_string() };
        let is = |p: String| files.binary_search_by(|f| f.path.as_str().cmp(&p)).ok();
        is(format!("{base}/__init__.py").trim_start_matches('/').to_string())
            .or_else(|| is(format!("{base}.py")))
            .or_else(|| is(format!("{base}.pyi")))
    }
}

impl<'p> Resolver<'p> {
    pub fn py_module(&self, from: usize, name: &str) -> Option<usize> {
        self.python.find(self.files, from, name)
    }

    pub(super) fn py_import(&self, f: usize, b: &Binding, depth: u8) -> Option<Target> {
        let depth = depth.checked_sub(1)?;
        let module = b.path.first()?;
        let found = self.py_module(f, module);
        let Some(name) = b.path.get(1).filter(|n| *n != "*") else {
            return Some(found.map_or(Target::External(module.clone()), Target::File));
        };
        if let Some(t) = found.and_then(|m| self.py_member(m, name, depth)) {
            return Some(t);
        }
        // `from package import module`, with or without an `__init__.py`.
        let dot = if module.ends_with('.') { "" } else { "." };
        let full = format!("{module}{dot}{name}");
        if let Some(m) = self.py_module(f, &full).filter(|m| Some(*m) != found) {
            return Some(Target::File(m));
        }
        Some(found.map_or(Target::External(full), Target::File))
    }

    /// An attribute of a module: defined there, or imported into it.
    fn py_member(&self, m: usize, name: &str, depth: u8) -> Option<Target> {
        let depth = depth.checked_sub(1)?;
        let file = &self.files[m];
        if let Some(i) = file.children(None).find(|&i| file.items[i].name == name) {
            return Some(Target::Item((m, i)));
        }
        let bindings = || file.imports.iter().filter(|i| i.parent.is_none()).flat_map(|i| &i.bindings);
        if let Some(b) = bindings().find(|b| b.local == name) {
            return self.py_import(m, b, depth);
        }
        bindings().filter(|b| b.local == "*").find_map(|b| {
            let star = self.py_module(m, &b.path[0]).filter(|s| *s != m)?;
            self.py_member(star, name, depth)
        })
    }

    pub(super) fn py_path(&self, ctx: Ctx, p: &[String], depth: u8) -> Option<Target> {
        let file = &self.files[ctx.file];
        let first = p.first()?;
        let locals = ctx.item.map_or(&[][..], |i| &file.items[i].local_uses);
        let from_class = || file.imports.iter().filter(|i| i.parent.is_none()).flat_map(|i| &i.bindings);
        // `import a.b` followed by `a.b.c`: the longest dotted match wins.
        let dotted = locals
            .iter()
            .chain(from_class())
            .filter(|b| b.path.len() == 1 && b.local.contains('.'))
            .filter(|b| b.local.split('.').eq(p.iter().map(String::as_str).take(b.local.split('.').count())))
            .max_by_key(|b| b.local.len());
        let (mut target, mut n) = match dotted {
            Some(b) => (self.py_import(ctx.file, b, depth)?, b.local.split('.').count()),
            None => match locals.iter().find(|b| b.local == *first) {
                Some(b) => (self.py_import(ctx.file, b, depth)?, 1),
                None => (self.py_member(ctx.file, first, depth)?, 1),
            },
        };
        while let (Target::File(m), Some(seg)) = (&target, p.get(n)) {
            let m = *m;
            let sub = || {
                let dir = dirname(&self.files[m].path);
                let init = self.files[m].path.ends_with("__init__.py");
                init.then(|| self.py_module(m, &format!(".{seg}"))).flatten().filter(|s| !dir.is_empty() && *s != m)
            };
            match self.py_member(m, seg, depth).or_else(|| sub().map(Target::File)) {
                Some(next) => target = next,
                None => return Some(target),
            }
            n += 1;
        }
        Some(match target {
            Target::Item(id) => Target::Item(self.descend(id, &p[n.min(p.len())..], depth)),
            Target::External(e) if n < p.len() => Target::External(format!("{e}.{}", p[n..].join("."))),
            t => t,
        })
    }
}
