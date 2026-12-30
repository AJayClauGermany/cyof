//! One self-contained HTML page. Files are sections in folder order, items are
//! subsections in source order, and navigation is plain anchors.

mod docs;

use crate::graph::Project;
use crate::model::*;
use crate::resolve::{Link, Target};
use std::collections::HashMap;
use std::fmt::Write;

const STYLE: &str = include_str!("style.css");
const SCRIPT: &str = include_str!("app.js");

/// Declarations longer than this are cut; the point is not to read the source.
const MAX_SIGNATURE_LINES: usize = 40;

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Percent-encodes what a URL fragment (or a path in a URL) cannot hold.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => out.push(b as char),
            b'/' | b':' | b'.' | b'_' | b'-' | b'~' | b'@' | b'$' | b'(' | b')' | b',' => out.push(b as char),
            b => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

struct Page<'a, 'p> {
    p: &'a Project<'p>,
    source_url: Option<&'a str>,
}

/// A folder and what it directly contains.
#[derive(Default)]
struct Dir {
    files: Vec<usize>,
    dirs: Vec<(String, Dir)>,
}

impl Dir {
    fn of(files: &[SourceFile]) -> Dir {
        let mut root = Dir::default();
        for (i, f) in files.iter().enumerate() {
            let mut at = &mut root;
            let mut parts: Vec<&str> = f.path.split('/').collect();
            parts.pop();
            for part in parts {
                let n = at.dirs.iter().position(|d| d.0 == part).unwrap_or_else(|| {
                    at.dirs.push((part.to_string(), Dir::default()));
                    at.dirs.len() - 1
                });
                at = &mut at.dirs[n].1;
            }
            at.files.push(i);
        }
        root
    }
}

pub fn render(p: &Project, source_url: Option<&str>) -> String {
    let page = Page { p, source_url };
    let tree = Dir::of(p.files);
    let mut o = String::new();
    let title = escape(&p.title);
    let _ = write!(
        o,
        "<!DOCTYPE html>\n<html lang=\"en\" data-theme=\"light\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"generator\" content=\"cyof\">\n<title>{title}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n"
    );
    page.sidebar(&mut o, &tree);
    o.push_str(
        "<main>\n<div id=\"bar\"><button id=\"menu\">Files</button><nav id=\"trail\" aria-label=\"Your trail\"></nav>\
         <button id=\"clear\" hidden>Clear trail</button>\
         <div id=\"find\" data-js hidden><input id=\"q\" type=\"search\" placeholder=\"Find an item (press /)\" \
         aria-label=\"Find an item\" autocomplete=\"off\" spellcheck=\"false\"><ul id=\"hits\" hidden></ul></div>\
         <button id=\"theme\" data-js hidden>Theme</button></div>\n",
    );
    page.start(&mut o, &tree);
    page.sections(&mut o, &tree, "");
    let _ = write!(o, "</main>\n<script>\n{SCRIPT}</script>\n</body>\n</html>\n");
    o
}

fn section_key(s: Section) -> String {
    format!("<span class=\"key s-{}\"></span>{}", s.class(), s.label())
}

fn lines(a: u32, b: u32) -> String {
    if a == b { format!("{a}") } else { format!("{a}–{b}") }
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// First sentence-ish line of a doc comment, for one-line summaries.
fn summary(doc: Option<&String>) -> String {
    let line =
        doc.and_then(|d| d.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with(['@', '#', '`', '=', '|'])));
    // Links and code spans read better bare in a one-line summary.
    let line: String = line.unwrap_or("").chars().filter(|c| !matches!(c, '`' | '[' | ']')).collect();
    let short: String = line.chars().take(140).collect();
    escape(&if short.len() < line.len() { format!("{short}…") } else { short })
}

impl Page<'_, '_> {
    fn href(&self, t: &Target) -> Option<String> {
        self.p.anchor(t).map(|a| format!("#{}", encode(a)))
    }

    fn label(&self, t: &Target) -> String {
        match t {
            Target::File(f) => self.p.files[*f].path.clone(),
            Target::Item(id) => self.p.qualified(*id),
            Target::External(e) => e.clone(),
        }
    }

    fn kind(&self, t: &Target) -> &'static str {
        match t {
            Target::Item(id) => self.p.item(*id).kind.label(),
            _ => "file",
        }
    }

    fn link(&self, t: &Target) -> String {
        let text = escape(&self.label(t));
        match self.href(t) {
            Some(h) => format!("<a class=\"mono t-{}\" href=\"{}\">{text}</a>", self.kind(t), escape(&h)),
            None => format!("<span class=\"mono ext\">{text}</span>"),
        }
    }

    fn line_ref(&self, f: usize, a: u32, b: u32) -> String {
        let text = format!("L{}", lines(a, b));
        match self.source_url {
            Some(u) => {
                let url = u.replace("{path}", &encode(&self.p.files[f].path)).replace("{line}", &a.to_string());
                format!("<a class=\"dim\" href=\"{}\">{text}</a>", escape(&url))
            }
            None => format!("<span class=\"dim\">{text}</span>"),
        }
    }

    fn sidebar(&self, o: &mut String, tree: &Dir) {
        let _ = write!(
            o,
            "<nav id=\"side\" aria-label=\"Project\">\n<h1><a href=\"#top\">{}</a></h1>\n",
            escape(&self.p.title)
        );
        if !self.p.entries.is_empty() {
            o.push_str("<h2>Start here</h2>\n");
            // Examples and tests can number in the hundreds; the start page has them.
            let main = |k: &str| !matches!(k, "example" | "test" | "bench" | "build script");
            for e in self.p.entries.iter().filter(|e| main(e.kind)).take(30) {
                let _ = writeln!(
                    o,
                    "<a href=\"{}\" title=\"{}\">{} <span class=\"dim\">{}</span></a>",
                    escape(&self.href(&e.target).unwrap_or_default()),
                    escape(&e.reason),
                    escape(&e.name),
                    e.kind
                );
            }
        }
        o.push_str("<h2>Files</h2>\n");
        self.side_dir(o, tree);
        o.push_str("</nav>\n");
    }

    fn side_dir(&self, o: &mut String, dir: &Dir) {
        for &f in &dir.files {
            let path = &self.p.files[f].path;
            let name = path.rsplit('/').next().unwrap_or(path);
            let _ =
                writeln!(o, "<a data-f=\"{}\" href=\"#{}\">{}</a>", escape(path), escape(&encode(path)), escape(name));
        }
        for (name, d) in &dir.dirs {
            let _ = writeln!(o, "<details open><summary>{}/</summary><div>", escape(name));
            self.side_dir(o, d);
            o.push_str("</div></details>\n");
        }
    }

    fn start(&self, o: &mut String, tree: &Dir) {
        let p = self.p;
        let items: usize = p.files.iter().map(|f| f.items.len()).sum();
        let mut langs: Vec<(&str, usize)> = vec![];
        for f in p.files {
            match langs.iter_mut().find(|l| l.0 == f.lang.name()) {
                Some(l) => l.1 += 1,
                None => langs.push((f.lang.name(), 1)),
            }
        }
        langs.sort_by_key(|l| (std::cmp::Reverse(l.1), l.0));
        let langs: Vec<String> = langs.iter().map(|(l, n)| format!("{n} {l}")).collect();
        let _ = write!(
            o,
            "<section id=\"top\">\n<h2>{}</h2>\n<p class=\"dim\">{} ({}), {}.</p>\n<h2>Start here</h2>\n",
            escape(&p.title),
            plural(p.files.len(), "file"),
            langs.join(", "),
            plural(items, "item")
        );
        if p.entries.is_empty() {
            o.push_str(
                "<p>No entry point was found. List yours under <code>entries</code> in <code>cyof.toml</code>.</p>\n",
            );
        } else {
            o.push_str("<table class=\"entries\">\n");
            for e in &p.entries {
                let _ = writeln!(
                    o,
                    "<tr><td>{}</td><td>{} {}</td><td>{}</td></tr>",
                    e.kind,
                    if e.name == self.label(&e.target) { String::new() } else { escape(&e.name) },
                    self.link(&e.target),
                    escape(&e.reason)
                );
            }
            o.push_str("</table>\n");
        }
        o.push_str("<h2>Structure</h2>\n<div class=\"legend\">");
        for s in Section::ALL {
            let _ = write!(o, "<span>{}</span>", section_key(s));
        }
        o.push_str("</div>\n<table class=\"tree\">\n");
        self.tree_rows(o, tree, "", 0);
        o.push_str("</table>\n");
        if !p.skipped.is_empty() {
            let _ = writeln!(o, "<p class=\"dim\">Skipped as too large: {}.</p>", escape(&p.skipped.join(", ")));
        }
        o.push_str("</section>\n");
    }

    fn tree_rows(&self, o: &mut String, dir: &Dir, path: &str, depth: usize) {
        let pad = depth as f32 * 1.1;
        for &f in &dir.files {
            let file = &self.p.files[f];
            let name = file.path.rsplit('/').next().unwrap_or(&file.path);
            let _ = write!(
                o,
                "<tr><td style=\"padding-left:{pad}rem\"><a class=\"mono\" href=\"#{}\">{}</a></td><td>",
                escape(&encode(&file.path)),
                escape(name)
            );
            self.strip(o, f, false);
            let _ = writeln!(o, "</td><td>{}</td><td>{}</td></tr>", file.lines, summary(file.doc.as_ref()));
        }
        for (name, d) in &dir.dirs {
            let full = format!("{path}{name}/");
            let _ = writeln!(
                o,
                "<tr><td style=\"padding-left:{pad}rem\"><a class=\"mono dim\" href=\"#{}\">{}/</a></td><td></td><td></td><td></td></tr>",
                escape(&encode(&full)),
                escape(name)
            );
            self.tree_rows(o, d, &full, depth + 1);
        }
    }

    /// The file as a bar: what each stretch of it is made of.
    fn strip(&self, o: &mut String, f: usize, linked: bool) {
        let file = &self.p.files[f];
        let segments = file.segments();
        let what: Vec<String> =
            segments.iter().map(|s| format!("{} {}", s.section.label(), lines(s.start, s.end))).collect();
        let _ = write!(o, "<div class=\"strip\" role=\"img\" aria-label=\"{}\">", escape(&what.join(", ")));
        for s in &segments {
            let grow = s.end + 1 - s.start;
            let tag = if linked { "a" } else { "i" };
            let href = if linked {
                format!(" href=\"#{}\"", escape(&encode(&self.segment_anchor(f, s))))
            } else {
                String::new()
            };
            let _ = write!(
                o,
                "<{tag} class=\"s-{}\"{href} style=\"flex:{grow}\" title=\"{}, lines {}\"></{tag}>",
                s.section.class(),
                s.section.label(),
                lines(s.start, s.end)
            );
        }
        o.push_str("</div>");
    }

    /// Where a stretch of the file is described on the page.
    fn segment_anchor(&self, f: usize, s: &Segment) -> String {
        let file = &self.p.files[f];
        let first = file.children(None).find(|&i| (s.start..=s.end).contains(&file.items[i].line));
        match first {
            Some(i) if s.section != Section::Imports => self.p.anchors[f][i].clone(),
            _ => file.path.clone(),
        }
    }

    fn sections(&self, o: &mut String, dir: &Dir, path: &str) {
        for &f in &dir.files {
            self.file(o, f);
        }
        for (name, d) in &dir.dirs {
            let full = format!("{path}{name}/");
            let _ = writeln!(o, "<h2 class=\"dir mono\" id=\"{0}\">{0}</h2>", escape(&full));
            self.sections(o, d, &full);
        }
    }

    fn file(&self, o: &mut String, f: usize) {
        let p = self.p;
        let file = &p.files[f];
        let id = escape(&file.path);
        let _ = write!(
            o,
            "<section class=\"file\" id=\"{id}\" data-n=\"{id}\" data-k=\"file\">\n<header><h3 class=\"mono\"><a href=\"#{}\">{id}</a></h3>\
             <span class=\"dim\">{}, {}{}</span></header>\n",
            escape(&encode(&file.path)),
            file.lang.name(),
            plural(file.lines as usize, "line"),
            if file.has_errors { ", partly unparsed" } else { "" }
        );
        docs::render(o, self, f, None, file.doc.as_deref());
        if file.lines > 0 {
            self.strip(o, f, true);
            self.outline(o, f);
        }
        if !p.imported_by[f].is_empty() {
            let _ = write!(
                o,
                "<details class=\"by\"><summary>Imported by {}</summary><div class=\"inline\">",
                plural(p.imported_by[f].len(), "file")
            );
            for &x in &p.imported_by[f] {
                o.push_str(&self.link(&Target::File(x)));
            }
            o.push_str("</div></details>\n");
        }
        if file.imports.iter().any(|i| i.parent.is_none()) {
            o.push_str("<h4>Imports</h4>\n<pre class=\"imports\">");
            self.imports(o, f, None);
            o.push_str("</pre>\n");
        }
        if !p.links[f].file.is_empty() {
            o.push_str("<h4>Top-level code</h4>\n");
            self.uses(o, f, &p.links[f].file);
        }
        for i in file.children(None) {
            self.item(o, f, i);
        }
        o.push_str("</section>\n");
    }

    /// The strip in words: each stretch, its lines, and the items in it.
    fn outline(&self, o: &mut String, f: usize) {
        let file = &self.p.files[f];
        let segments = file.segments();
        if segments.is_empty() {
            return;
        }
        o.push_str("<table class=\"outline\">\n");
        for s in segments {
            let _ = write!(o, "<tr><td>{}</td><td>{}</td><td>", section_key(s.section), lines(s.start, s.end));
            let inside = |l: u32| s.start <= l && l <= s.end;
            for i in file.children(None).filter(|&i| inside(file.items[i].line)) {
                o.push_str(&self.link(&Target::Item((f, i))));
            }
            if s.section == Section::Imports {
                let n = file.imports.iter().filter(|i| i.parent.is_none() && inside(i.line)).count();
                let _ = write!(o, "<span class=\"dim\">{}</span>", plural(n, "statement"));
            }
            o.push_str("</td></tr>\n");
        }
        o.push_str("</table>\n");
    }

    /// Import statements as written, with every known name linked. Blank lines
    /// mark where other code sits between them.
    fn imports(&self, o: &mut String, f: usize, parent: Option<usize>) {
        let file = &self.p.files[f];
        let links = &self.p.links[f];
        let mut last: Option<u32> = None;
        for (n, import) in file.imports.iter().enumerate().filter(|(_, i)| i.parent == parent) {
            if let Some(end) = last {
                o.push_str(if import.line > end + 1 { "\n\n" } else { "\n" });
            }
            last = Some(import.end_line);
            let mut names: HashMap<&str, &Target> = HashMap::new();
            for (b, (local, t)) in import.bindings.iter().zip(&links.imports[n]) {
                if !matches!(t, Target::External(_)) {
                    names.insert(b.path.last().map_or("", String::as_str), t);
                    names.insert(local, t);
                }
            }
            let module = links.modules[n].as_ref().filter(|t| !matches!(t, Target::External(_)));
            let spec = import.bindings.first().and_then(|b| b.path.first()).map_or("", String::as_str);
            match module.and_then(|m| Some((import.text.split_once(spec)?, self.href(m)?))) {
                Some(((before, after), href)) if !spec.is_empty() => {
                    o.push_str(&self.linkify(before, &names));
                    let _ = write!(o, "<a class=\"t-file\" href=\"{}\">{}</a>", escape(&href), escape(spec));
                    o.push_str(&self.linkify(after, &names));
                }
                _ => o.push_str(&self.linkify(&import.text, &names)),
            }
        }
    }

    /// Escapes code, linking the identifiers in `names`.
    fn linkify(&self, code: &str, names: &HashMap<&str, &Target>) -> String {
        let mut out = String::with_capacity(code.len() * 2);
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let mut rest = code;
        while !rest.is_empty() {
            let is_word = rest.starts_with(word);
            let end = rest.find(|c| word(c) != is_word).unwrap_or(rest.len());
            let (token, tail) = rest.split_at(end);
            match names.get(token).filter(|_| is_word).and_then(|t| Some((self.href(t)?, self.kind(t)))) {
                Some((href, kind)) => {
                    let _ = write!(out, "<a class=\"t-{kind}\" href=\"{}\">{}</a>", escape(&href), escape(token));
                }
                None => out.push_str(&escape(token)),
            }
            rest = tail;
        }
        out
    }

    fn signature(&self, o: &mut String, f: usize, i: usize) {
        let item = &self.p.files[f].items[i];
        let all: Vec<&str> = item.signature.lines().collect();
        if all.is_empty() || item.kind == Kind::Style && item.signature == item.name {
            return;
        }
        let shown = all[..all.len().min(MAX_SIGNATURE_LINES)].join("\n");
        let mut names: HashMap<&str, &Target> = HashMap::new();
        for l in self.p.links[f].items[i].iter().filter(|l| l.certain) {
            if let Target::Item(id) = l.target {
                let to = self.p.item(id);
                if to.kind.is_type() || matches!(to.kind, Kind::Macro) {
                    names.entry(&to.name).or_insert(&l.target);
                }
            }
        }
        let _ = write!(o, "<pre class=\"sig\">{}", self.linkify(&shown, &names));
        if all.len() > MAX_SIGNATURE_LINES {
            let _ = write!(o, "\n<span class=\"dim\">… {} more lines</span>", all.len() - MAX_SIGNATURE_LINES);
        }
        o.push_str("</pre>\n");
    }

    fn item(&self, o: &mut String, f: usize, i: usize) {
        let p = self.p;
        let file = &p.files[f];
        let item = &file.items[i];
        let links = &p.links[f].items[i];
        let anchor = &p.anchors[f][i];
        let folded = item.test && !file.test && item.kind == Kind::Module;
        if folded {
            let _ =
                writeln!(o, "<details class=\"tests\"><summary>Tests in <code>{}</code></summary>", escape(&item.name));
        }
        let vis = match item.vis {
            Vis::Public => "public",
            Vis::Restricted => "restricted",
            Vis::Private => "private",
        };
        let label = p.qualified((f, i));
        let shown = label.strip_prefix("impl ").filter(|_| item.kind == Kind::Impl).unwrap_or(&label);
        let kind = item.kind.label();
        let _ = write!(
            o,
            "<article class=\"item v-{vis}\" id=\"{0}\" data-n=\"{1}\" data-k=\"{kind}\">\n<header><h5 class=\"mono\"><span class=\"k\">{kind}</span> \
             <a class=\"t-{kind}\" href=\"#{2}\">{3}</a></h5><span class=\"dim\">{vis}{4}</span>{5}</header>\n",
            escape(anchor),
            escape(&label),
            escape(&encode(anchor)),
            escape(shown),
            if item.test { ", test" } else { "" },
            self.line_ref(f, item.line, item.end_line)
        );
        if !matches!(item.kind, Kind::Impl | Kind::Module) {
            self.signature(o, f, i);
        }
        docs::render(o, self, f, Some(i), item.doc.as_deref());

        let impls = p.resolver.impls((f, i));
        if !impls.is_empty() {
            o.push_str("<p class=\"lead\">Implementations</p>\n<div class=\"inline\">");
            for &(xf, xi) in impls {
                let methods: Vec<usize> = p.files[xf].children(Some(xi)).collect();
                if p.item((xf, xi)).impl_trait.is_none() && !methods.is_empty() {
                    methods.iter().for_each(|&m| o.push_str(&self.link(&Target::Item((xf, m)))));
                } else {
                    o.push_str(&self.link(&Target::Item((xf, xi))));
                }
            }
            o.push_str("</div>\n");
        }
        if !links.is_empty() {
            self.uses(o, f, links);
        }
        self.used_by(o, f, i);
        if file.imports.iter().any(|x| x.parent == Some(i)) {
            o.push_str("<pre class=\"imports\">");
            self.imports(o, f, Some(i));
            o.push_str("</pre>\n");
        }
        for c in file.children(Some(i)) {
            self.item(o, f, c);
        }
        o.push_str("</article>\n");
        if folded {
            o.push_str("</details>\n");
        }
    }

    /// The next steps: what this code refers to, in order of first use.
    fn uses(&self, o: &mut String, f: usize, links: &[Link]) {
        let inside: Vec<&Link> = links.iter().filter(|l| !matches!(l.target, Target::External(_))).collect();
        if !inside.is_empty() {
            o.push_str("<p class=\"lead\">Uses, in order</p>\n<ul class=\"uses\">\n");
            for l in inside {
                let (place, doc) = match &l.target {
                    Target::Item(id) if id.0 == f => ("", self.p.item(*id).doc.as_ref()),
                    Target::Item(id) => (self.p.files[id.0].path.as_str(), self.p.item(*id).doc.as_ref()),
                    Target::File(x) => ("", self.p.files[*x].doc.as_ref()),
                    Target::External(_) => continue,
                };
                let _ = write!(o, "<li>{}", self.link(&l.target));
                if !l.certain {
                    o.push_str("<span class=\"maybe\" title=\"Matched by name: the type it is called on is not known\">possible</span>");
                }
                if !place.is_empty() {
                    let _ = write!(o, "<span class=\"dim mono\">{}</span>", escape(place));
                }
                let _ = writeln!(o, "<span class=\"dim\">{}</span></li>", summary(doc));
            }
            o.push_str("</ul>\n");
        }
        let outside: Vec<String> = links
            .iter()
            .filter_map(|l| match &l.target {
                Target::External(e) => Some(format!("<code>{}</code>", escape(e))),
                _ => None,
            })
            .collect();
        if !outside.is_empty() {
            let _ = writeln!(o, "<p class=\"lead\">Outside the project: {}</p>", outside.join(", "));
        }
    }

    fn used_by(&self, o: &mut String, f: usize, i: usize) {
        let Some(users) = self.p.used_by.get(&(f, i)) else { return };
        let _ = writeln!(o, "<details class=\"by\"><summary>Used by {}</summary><ul class=\"uses\">", users.len());
        for u in users {
            let _ = write!(o, "<li>{}", self.link(&u.from));
            if !u.certain {
                o.push_str("<span class=\"maybe\">possible</span>");
            }
            if let Target::Item(id) = u.from
                && id.0 != f
            {
                let _ = write!(o, "<span class=\"dim mono\">{}</span>", escape(&self.p.files[id.0].path));
            }
            o.push_str("</li>\n");
        }
        o.push_str("</ul></details>\n");
    }
}
