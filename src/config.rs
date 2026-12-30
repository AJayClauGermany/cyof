//! `cyof.toml`: optional, and only ever about what to show.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Heading of the page. Defaults to the folder's name.
    pub title: Option<String>,
    /// Starting points, as `path` or `path::item`, listed before detected ones.
    pub entries: Vec<String>,
    /// Set to `false` to list only `entries`.
    pub detect_entries: Option<bool>,
    /// Glob patterns to leave out, in `.gitignore` syntax.
    pub exclude: Vec<String>,
    /// Where line numbers link to; `{path}` and `{line}` are filled in.
    pub source_url: Option<String>,
}

impl Config {
    pub fn load(root: &Path) -> Result<Config> {
        let path = root.join("cyof.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("in {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }
}
