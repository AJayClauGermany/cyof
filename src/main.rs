use anyhow::{Context, Result, bail};
use clap::Parser;
use cyof::{config::Config, graph::Project, json, render, scan};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Choose your own flow through a codebase.
///
/// Reads a project and writes one HTML page: start at an entry point and follow
/// links to whatever each item uses.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Project folder
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Where to write; `-` for stdout [default: cyof.html, or cyof.json with --json]
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Write the graph as JSON instead of a page
    #[arg(long)]
    json: bool,
    /// Starting point as `path` or `path::item` (repeatable; adds to cyof.toml)
    #[arg(short, long = "entry", value_name = "ENTRY")]
    entries: Vec<String>,
    /// Pattern to leave out, in .gitignore syntax (repeatable; adds to cyof.toml)
    #[arg(short = 'x', long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// Page title [default: the folder's name]
    #[arg(long)]
    title: Option<String>,
    /// Link line numbers to source, e.g. `https://host/repo/blob/main/{path}#L{line}`
    #[arg(long, value_name = "URL")]
    source_url: Option<String>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let root = cli.path.canonicalize().with_context(|| format!("cannot open {}", cli.path.display()))?;
    if !root.is_dir() {
        bail!("{} is not a folder", cli.path.display());
    }
    let mut config = Config::load(&root)?;
    config.entries.extend(cli.entries);
    config.exclude.extend(cli.exclude);
    let folder = root.file_name().map_or("project".into(), |n| n.to_string_lossy().into_owned());
    let title = cli.title.or(config.title.clone()).unwrap_or(folder);
    let source_url = cli.source_url.or(config.source_url.clone());

    let output = cli.output.unwrap_or_else(|| if cli.json { "cyof.json" } else { "cyof.html" }.into());

    let mut scan = scan::scan(&root, &config.exclude)?;
    // The page from last time is not part of the project.
    if let Some(own) = output.canonicalize().ok().and_then(|o| Some(o.strip_prefix(&root).ok()?.to_path_buf())) {
        scan.files.retain(|f| Path::new(&f.path) != own);
    }
    if scan.files.is_empty() {
        bail!("no Rust, JavaScript, TypeScript, Python, HTML or CSS files in {}", root.display());
    }
    let project = Project::new(&scan, &config, title)?;
    let out = if cli.json {
        serde_json::to_string_pretty(&json::render(&project))? + "\n"
    } else {
        render::render(&project, source_url.as_deref())
    };
    if output == Path::new("-") {
        std::io::stdout().write_all(out.as_bytes())?;
        return Ok(());
    }
    std::fs::write(&output, &out).with_context(|| format!("writing {}", output.display()))?;
    let items: usize = project.files.iter().map(|f| f.items.len()).sum();
    eprintln!(
        "{}: {} files, {items} items, {} entry points",
        output.display(),
        project.files.len(),
        project.entries.len()
    );
    for e in project.entries.iter().take(10) {
        eprintln!("  {} {} ({})", e.kind, e.name, e.reason);
    }
    if project.entries.len() > 10 {
        eprintln!("  … and {} more", project.entries.len() - 10);
    }
    Ok(())
}
