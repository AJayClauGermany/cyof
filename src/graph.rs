//! The analysed project: files, items, links both ways, and stable names.

use crate::config::Config;
use crate::entries::{self, Entry};
use crate::model::*;
use crate::resolve::{Id, Links, Resolver, Target};
use crate::scan::Scan;
use anyhow::{Result, bail};
use std::collections::{BTreeSet, HashMap};

/// Something that mentions something else.
#[derive(Clone, Debug)]
pub struct User {
    pub from: Target,
    pub certain: bool,
}

pub struct Project<'p> {
    pub title: String,
    pub files: &'p [SourceFile],
    pub skipped: &'p [String],
    pub links: Vec<Links>,
    pub entries: Vec<Entry>,
    /// Unique per project, readable, and stable across runs.
    pub anchors: Vec<Vec<String>>,
    pub used_by: HashMap<Id, Vec<User>>,
    /// Files whose imports (or `mod` lines) lead to each file.
    pub imported_by: Vec<BTreeSet<usize>>,
    pub resolver: Resolver<'p>,
}

impl<'p> Project<'p> {
    pub fn new(scan: &'p Scan, config: &Config, title: String) -> Result<Project<'p>> {
        let files = &scan.files[..];
        let resolver = Resolver::new(files, &scan.manifests);
        let links = resolver.links();
        let anchors: Vec<Vec<String>> = files.iter().map(anchors).collect();

        let mut entries = vec![];
        for spec in &config.entries {
            let target = find(files, &anchors, spec)?;
            entries.push(Entry { kind: "chosen", name: spec.clone(), target, reason: "configured".into() });
        }
        if config.detect_entries != Some(false) {
            for e in entries::detect(scan, &resolver) {
                if !entries.iter().any(|x| x.target == e.target) {
                    entries.push(e);
                }
            }
        }

        let mut used_by: HashMap<Id, Vec<User>> = HashMap::new();
        let mut imported_by = vec![BTreeSet::new(); files.len()];
        for (f, l) in links.iter().enumerate() {
            let mut note = |from: Target, links: &[crate::resolve::Link]| {
                for l in links {
                    if let Target::Item(id) = l.target {
                        used_by.entry(id).or_default().push(User { from: from.clone(), certain: l.certain });
                    }
                }
            };
            note(Target::File(f), &l.file);
            for (i, item) in l.items.iter().enumerate() {
                note(Target::Item((f, i)), item);
            }
            let imports = l.imports.iter().flatten().map(|b| &b.1).chain(l.modules.iter().flatten());
            let direct = l.file.iter().chain(l.items.iter().flatten()).map(|l| &l.target);
            for t in imports.chain(direct.filter(|t| matches!(t, Target::File(_)))) {
                match t {
                    Target::File(t) | Target::Item((t, _)) if *t != f => {
                        imported_by[*t].insert(f);
                    }
                    _ => {}
                }
            }
        }
        Ok(Project { title, files, skipped: &scan.skipped, links, entries, anchors, used_by, imported_by, resolver })
    }

    pub fn item(&self, id: Id) -> &'p Item {
        &self.files[id.0].items[id.1]
    }

    /// The anchor of a target inside the page.
    pub fn anchor(&self, t: &Target) -> Option<&str> {
        match t {
            Target::File(f) => Some(&self.files[*f].path),
            Target::Item((f, i)) => Some(&self.anchors[*f][*i]),
            Target::External(_) => None,
        }
    }

    /// An item's name with what it belongs to: `Config::load`.
    pub fn qualified(&self, id: Id) -> String {
        qualified(&self.files[id.0], id.1)
    }
}

/// Resolves a user-given `path` or `path::item`.
fn find(files: &[SourceFile], anchors: &[Vec<String>], spec: &str) -> Result<Target> {
    let spec = spec.trim_start_matches("./");
    let path = spec.split("::").next().unwrap_or(spec);
    let Some(f) = files.iter().position(|f| f.path == path) else {
        bail!("entry `{spec}`: there is no analysed file `{path}`");
    };
    if path == spec {
        return Ok(Target::File(f));
    }
    match anchors[f].iter().position(|a| a == spec) {
        Some(i) => Ok(Target::Item((f, i))),
        None => bail!("entry `{spec}`: `{path}` has no such item"),
    }
}

fn separator(lang: Lang) -> &'static str {
    if lang == Lang::Rust { "::" } else { "." }
}

fn owner_name(item: &Item) -> String {
    match (&item.impl_of, &item.impl_trait) {
        (Some(Ty::Path(p)), None) => p.last().cloned().unwrap_or_default(),
        (Some(_), Some(_)) => format!("<{}>", item.name.replacen(" for ", " as ", 1)),
        _ => item.name.clone(),
    }
}

fn qualified(file: &SourceFile, i: usize) -> String {
    let item = &file.items[i];
    match item.parent {
        Some(p) if item.kind == Kind::Method => {
            format!("{}{}{}", owner_name(&file.items[p]), separator(file.lang), item.name)
        }
        _ if item.kind == Kind::Impl => format!("impl {}", item.name),
        _ => item.name.clone(),
    }
}

fn anchors(file: &SourceFile) -> Vec<String> {
    let mut seen: HashMap<String, u32> = HashMap::new();
    let mut out: Vec<String> = vec![];
    for item in &file.items {
        let own = match (item.kind, &item.impl_trait) {
            (Kind::Impl, _) => slug(&format!("impl {}", item.name)),
            _ => item.name.split_whitespace().collect::<Vec<_>>().join("-"),
        };
        let base = match item.parent {
            // Members of a plain `impl Foo` read as `Foo::member`.
            Some(p) if file.items[p].kind == Kind::Impl && file.items[p].impl_trait.is_none() => {
                let outer = file.items[p].parent.map_or(&file.path, |o| &out[o]);
                format!("{outer}::{}", slug(&owner_name(&file.items[p])))
            }
            Some(p) => out[p].clone(),
            None => file.path.clone(),
        };
        let name = format!("{base}::{own}");
        let n = seen.entry(name.clone()).or_default();
        *n += 1;
        out.push(if *n == 1 { name } else { format!("{name}~{n}") });
    }
    out
}

fn slug(s: &str) -> String {
    let words: Vec<&str> = s.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect();
    words.join("-")
}
