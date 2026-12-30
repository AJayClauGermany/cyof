//! Doc comments that already exist, shown as written.

use super::{Page, escape};
use crate::model::Lang;
use pulldown_cmark::{BrokenLink, CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd, html};
use std::fmt::Write;

pub(super) fn render(o: &mut String, page: &Page, f: usize, item: Option<usize>, doc: Option<&str>) {
    let Some(doc) = doc.filter(|d| !d.trim().is_empty()) else { return };
    let lang = page.p.files[f].lang;
    // Docstrings and CSS comments have no agreed markup.
    if !matches!(lang, Lang::Rust | Lang::JavaScript | Lang::TypeScript) {
        let (first, rest) = split(doc);
        let _ = writeln!(o, "<div class=\"doc plain\">{}</div>", escape(first));
        if !rest.is_empty() {
            let _ = writeln!(
                o,
                "<details class=\"more\"><summary>More</summary><div class=\"doc plain\">{}</div></details>",
                escape(rest)
            );
        }
        return;
    }
    let (first, rest) = split(doc);
    let _ = writeln!(o, "<div class=\"doc\">{}</div>", markdown(page, f, item, first, doc));
    if !rest.is_empty() {
        let _ = writeln!(
            o,
            "<details class=\"more\"><summary>More</summary><div class=\"doc\">{}</div></details>",
            markdown(page, f, item, rest, doc)
        );
    }
}

/// The opening paragraph, and everything after it.
fn split(doc: &str) -> (&str, &str) {
    let doc = doc.trim();
    match doc.find("\n\n") {
        Some(at) if !doc.starts_with("```") => (&doc[..at], doc[at..].trim()),
        _ => (doc, ""),
    }
}

fn markdown(page: &Page, f: usize, item: Option<usize>, text: &str, whole: &str) -> String {
    let resolve = |name: &str| {
        let target = page.p.resolver.doc_link(f, item, name)?;
        page.href(&target)
    };
    // `[name]: target` definitions may sit in the part being shown separately.
    let definition = |name: &str| {
        let key = format!("[{name}]:");
        whole.lines().find_map(|l| l.trim().strip_prefix(&key).map(|t| t.trim().to_string()))
    };
    let mut broken = |link: BrokenLink| {
        let to = definition(&link.reference).unwrap_or(link.reference.to_string());
        let url = if to.starts_with("http") { Some(to) } else { resolve(&to) };
        url.map(|u| (CowStr::from(u), CowStr::from("")))
    };
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let parser = Parser::new_with_broken_link_callback(text, options, Some(&mut broken));
    let mut open_links: Vec<bool> = vec![];
    let mut in_rust = false;
    let mut events: Vec<Event> = vec![];
    for e in parser {
        let event = match e {
            // Raw HTML in a comment is text here, never markup.
            Event::Html(t) | Event::InlineHtml(t) => Event::Text(t),
            Event::Start(Tag::Heading { .. }) => {
                events.push(Event::Start(Tag::Paragraph));
                Event::Start(Tag::Strong)
            }
            Event::End(TagEnd::Heading(_)) => {
                events.push(Event::End(TagEnd::Strong));
                Event::End(TagEnd::Paragraph)
            }
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => continue,
            Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
                let web =
                    dest_url.starts_with("https://") || dest_url.starts_with("http://") || dest_url.starts_with('#');
                let url = if web { Some(dest_url) } else { resolve(&dest_url).map(CowStr::from) };
                open_links.push(url.is_some());
                match url {
                    Some(dest_url) => Event::Start(Tag::Link { link_type, dest_url, title, id }),
                    None => continue,
                }
            }
            Event::End(TagEnd::Link) if !open_links.pop().unwrap_or(false) => continue,
            Event::Start(Tag::CodeBlock(ref kind)) => {
                in_rust = page.p.files[f].lang == Lang::Rust
                    && match kind {
                        CodeBlockKind::Fenced(l) => {
                            l.is_empty()
                                || l.split(',')
                                    .any(|l| matches!(l.trim(), "rust" | "no_run" | "ignore" | "should_panic"))
                        }
                        CodeBlockKind::Indented => true,
                    };
                e
            }
            Event::End(TagEnd::CodeBlock) => {
                in_rust = false;
                e
            }
            // rustdoc hides `# ` lines in examples.
            Event::Text(ref t) if in_rust && t.lines().any(|l| l == "#" || l.starts_with("# ")) => {
                let kept: Vec<&str> =
                    t.split_inclusive('\n').filter(|l| l.trim_end() != "#" && !l.starts_with("# ")).collect();
                Event::Text(CowStr::from(kept.concat()))
            }
            e => e,
        };
        events.push(event);
    }
    let mut out = String::new();
    html::push_html(&mut out, events.into_iter());
    out
}
