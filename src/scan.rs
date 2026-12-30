//! Finds the files worth reading and runs extraction over them.

use crate::lang;
use crate::model::{Lang, SourceFile};
use anyhow::{Context, Result};
use ignore::{WalkBuilder, overrides::OverrideBuilder};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::path::Path;

/// Generated or minified files past this size drown out everything else.
const MAX_BYTES: u64 = 1_500_000;

pub struct Scan {
    pub files: Vec<SourceFile>,
    /// Project manifests by path: where languages declare their entry points.
    pub manifests: BTreeMap<String, String>,
    pub skipped: Vec<String>,
}

pub fn scan(root: &Path, exclude: &[String]) -> Result<Scan> {
    let mut overrides = OverrideBuilder::new(root);
    for d in ["node_modules", "target", "__pycache__", ".venv", "venv", "dist", "*.min.js", "*.min.css", "*.d.ts.map"] {
        overrides.add(&format!("!{d}"))?;
    }
    for e in exclude {
        overrides.add(&format!("!{e}")).with_context(|| format!("invalid exclude pattern `{e}`"))?;
    }
    let mut sources = vec![];
    let mut manifests = BTreeMap::new();
    let mut skipped = vec![];
    // Ignore files apply whether or not this is a git checkout.
    for entry in WalkBuilder::new(root).overrides(overrides.build()?).require_git(false).build() {
        let entry = entry?;
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let rel = entry.path().strip_prefix(root).unwrap_or(entry.path());
        let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        if is_manifest(&rel)
            && let Ok(text) = std::fs::read_to_string(entry.path())
        {
            manifests.insert(rel.clone(), text);
        }
        if let Some(lang) = Lang::from_path(&rel) {
            if entry.metadata().is_ok_and(|m| m.len() > MAX_BYTES) {
                skipped.push(rel);
            } else {
                sources.push((rel, lang, entry.into_path()));
            }
        }
    }
    sources.sort_by(|a, b| a.0.cmp(&b.0));
    skipped.sort();
    // Reserved, not used: pages are only touched by deeply nested code.
    let pool = rayon::ThreadPoolBuilder::new().stack_size(256 << 20).build()?;
    let read = || {
        sources
            .par_iter()
            .map(|(rel, lang, path)| {
                let bytes = std::fs::read(path).with_context(|| format!("reading {rel}"))?;
                Ok(lang::extract(rel, *lang, &String::from_utf8_lossy(&bytes)))
            })
            .collect::<Result<Vec<_>>>()
    };
    let files = pool.install(read)?;
    Ok(Scan { files, manifests, skipped })
}

fn is_manifest(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    matches!(name, "Cargo.toml" | "package.json" | "pyproject.toml" | "setup.py" | "setup.cfg")
        || (name.starts_with("tsconfig") && name.ends_with(".json"))
        || name == "jsconfig.json"
        || name.starts_with("vite.config.")
}

pub fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

/// Joins and normalises; `None` when the result leaves the project.
pub fn join(dir: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for p in rel.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}
