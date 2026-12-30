//! What the graph says about small projects whose right answers are known.

use cyof::{config::Config, graph::Project, json, render, scan};
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};
use std::path::Path;

fn with<T>(name: &str, config: Config, f: impl FnOnce(&Project) -> T) -> T {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    let scan = scan::scan(&root, &config.exclude).unwrap();
    f(&Project::new(&scan, &config, name.into()).unwrap())
}

fn graph(name: &str) -> Value {
    with(name, Config::default(), json::render)
}

fn node<'v>(g: &'v Value, id: &str) -> &'v Value {
    g["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|f| f["items"].as_array().unwrap().iter().chain([f]))
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no `{id}`"))
}

/// Internal links in order; uncertain ones are marked with `?`.
fn uses(g: &Value, id: &str) -> Vec<String> {
    let uses = node(g, id)["uses"].as_array().unwrap();
    uses.iter()
        .filter_map(|u| Some(format!("{}{}", if u["certain"] == true { "" } else { "?" }, u["id"].as_str()?)))
        .collect()
}

fn names(g: &Value, file: &str) -> Vec<(String, String)> {
    let imports = node(g, file)["imports"].as_array().unwrap();
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    imports
        .iter()
        .flat_map(|i| i["names"].as_array().unwrap())
        .map(|n| {
            (
                text(&n["name"]),
                if n["id"].is_null() { "ext ".to_string() + &text(&n["external"]) } else { text(&n["id"]) },
            )
        })
        .collect()
}

fn entries(g: &Value) -> Vec<(&str, &str, &str)> {
    g["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["name"].as_str().unwrap(), e["id"].as_str().unwrap()))
        .collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.into(), b.into())
}

#[test]
fn rust_main_reads_as_a_sequence_of_steps() {
    let g = graph("rust");
    // `report` is both a local and a module; `order` comes from a loop over
    // `parse`'s result; `totals` is only visible inside a macro.
    assert_eq!(
        uses(&g, "src/main.rs::main"),
        [
            "src/report.rs::Summary",
            "src/order.rs::parse",
            "src/store/mod.rs::Store::open",
            "src/store/mod.rs::Store::place",
            "src/order.rs::Order::audit",
            "src/report.rs::totals",
            "src/report.rs::Summary::show",
        ]
    );
}

#[test]
fn rust_methods_resolve_through_fields_and_traits() {
    let g = graph("rust");
    assert_eq!(
        uses(&g, "src/store/mod.rs::Store::place"),
        ["src/order.rs::Order", "src/store/mod.rs::Store::check", "src/store/backend.rs::Backend::persist"]
    );
    assert_eq!(
        uses(&g, "src/report.rs::totals"),
        ["src/store/mod.rs::Store", "src/store/backend.rs::Backend::size_hint"]
    );
    assert_eq!(uses(&g, "src/lib.rs::impl-fmt-Display-for-Error::fmt"), ["src/lib.rs::helper"]);
    assert_eq!(uses(&g, "tests/smoke.rs::opens"), ["src/store/mod.rs::Store::open"]);
}

#[test]
fn rust_enum_globs_bring_in_variants_only() {
    let g = graph("rust");
    assert_eq!(uses(&g, "src/report.rs::level"), ["src/report.rs::Level"]);
    // `String` occurs in the enum's declaration but is not a variant.
    assert_eq!(uses(&g, "src/report.rs::blank"), [""; 0]);
    assert_eq!(uses(&g, "src/report.rs::local_glob"), ["src/report.rs::Summary", "src/report.rs::Level"]);
}

#[test]
fn rust_imports_and_entries() {
    let g = graph("rust");
    assert_eq!(
        names(&g, "src/lib.rs"),
        [
            pair("Order", "src/order.rs::Order"),
            pair("parse", "src/order.rs::parse"),
            pair("Store", "src/store/mod.rs::Store"),
            pair("fmt", "ext std::fmt"),
            pair("*", "src/lib.rs"),
        ]
    );
    assert_eq!(uses(&g, "src/lib.rs::store"), ["src/store/mod.rs"]);
    assert_eq!(
        entries(&g),
        [
            ("binary", "my-shop", "src/main.rs::main"),
            ("library", "my_shop", "src/lib.rs"),
            ("test", "smoke", "tests/smoke.rs")
        ]
    );
}

#[test]
fn sections_follow_source_order() {
    let g = graph("rust");
    let sections: Vec<String> = node(&g, "src/lib.rs")["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| format!("{} {}-{}", s["section"].as_str().unwrap(), s["start"], s["end"]))
        .collect();
    // The second `use`, stranded mid-file, is its own stretch.
    assert_eq!(sections, ["private 3-3", "public 4-7", "private 9-13", "imports 15-15", "public 17-28", "tests 30-38"]);
}

#[test]
fn web_entry_leads_from_html_through_scripts() {
    let g = graph("web");
    assert_eq!(names(&g, "index.html"), [pair("", "src/base.css"), pair("", "src/main.tsx"), pair("", "legacy.js")]);
    assert_eq!(uses(&g, "index.html"), ["src/base.css::.page", "legacy.js::greet", "about.html"]);
    assert_eq!(
        entries(&g),
        [
            ("page", "Demo", "index.html"),
            ("page", "About", "about.html"),
            ("script", "npm run start", "src/server.cjs"),
            ("root", "src/worker.ts", "src/worker.ts"),
        ]
    );
}

#[test]
fn typescript_follows_reexports_aliases_and_types() {
    let g = graph("web");
    assert_eq!(
        names(&g, "src/main.tsx"),
        [
            pair("createRoot", "ext react-dom/client: createRoot"),
            pair("App", "src/components/App.tsx::App"),
            pair("v", "src/components/version.ts::version"),
            pair("styles", "src/app.module.css"),
            pair("api", "src/api.ts"),
        ]
    );
    assert_eq!(
        uses(&g, "src/main.tsx::boot"),
        ["src/api.ts::Client::load", "src/api.ts::User::rename", "src/components/version.ts::version", "src/worker.ts",]
    );
    assert_eq!(
        uses(&g, "src/main.tsx"),
        ["src/main.tsx::boot", "src/components/App.tsx::App", "src/app.module.css::.shell"]
    );
    assert_eq!(
        uses(&g, "src/api.ts::Client::load"),
        ["src/api.ts::User", "src/api.ts::Base::log", "src/api.ts::Client::#fresh"]
    );
    // `.page` is styled by a sheet this file never imports: likely, not sure.
    assert_eq!(
        uses(&g, "src/components/App.tsx::App"),
        [
            "src/components/App.tsx::Props",
            "?src/base.css::.page",
            "src/components/App.tsx::Row",
            "src/api.ts::User::label"
        ]
    );
}

#[test]
fn commonjs_and_css() {
    let g = graph("web");
    assert_eq!(uses(&g, "src/server.cjs"), ["src/http.cjs::start", "src/http.cjs::stop"]);
    assert_eq!(names(&g, "src/base.css"), [pair("", "src/theme.css")]);
    assert_eq!(uses(&g, "src/base.css::.page"), ["src/theme.css::--ink", "src/base.css::@fade"]);
}

#[test]
fn python_main_reads_as_a_sequence_of_steps() {
    let g = graph("python");
    assert_eq!(
        uses(&g, "src/shop/cli.py::main"),
        [
            "src/shop/store.py::Store::open",
            "src/shop/store.py::Store::save",
            "src/shop/store.py::Order::audit",
            "src/shop/store.py::Base::close",
            "src/shop/util.py::helper",
            "src/shop/store.py::make",
            "src/shop/store.py::_hidden",
        ]
    );
    assert_eq!(
        uses(&g, "src/shop/store.py::Store::save"),
        ["src/shop/store.py::Store::_write", "src/shop/store.py::Order::audit"]
    );
    assert_eq!(
        uses(&g, "tests/test_store.py::test_open"),
        ["src/shop/store.py::Store::open", "src/shop/store.py::Store::save"]
    );
    assert_eq!(
        names(&g, "src/shop/__init__.py"),
        [pair("Store", "src/shop/store.py::Store"), pair("cli", "src/shop/cli.py")]
    );
    assert_eq!(
        entries(&g),
        [
            ("command", "shop", "src/shop/cli.py::main"),
            ("command", "python -m shop", "src/shop/__main__.py"),
            ("script", "src/shop/cli.py", "src/shop/cli.py"),
            ("library", "shop", "src/shop/__init__.py"),
        ]
    );
}

#[test]
fn chosen_entries_come_first_and_must_exist() {
    let config = |e: &str| Config { entries: vec![e.into()], ..Config::default() };
    with("rust", config("src/order.rs::parse"), |p| {
        assert_eq!(p.entries[0].kind, "chosen");
        assert_eq!(p.anchor(&p.entries[0].target), Some("src/order.rs::parse"));
        assert!(p.entries.len() > 1);
    });
    let only = Config { detect_entries: Some(false), ..config("src/order.rs") };
    with("rust", only, |p| assert_eq!(p.entries.len(), 1));

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rust");
    let scan = scan::scan(&root, &[]).unwrap();
    let error = Project::new(&scan, &config("src/order.rs::nope"), String::new()).err().unwrap();
    assert!(error.to_string().contains("no such item"), "{error}");
}

#[test]
fn exclude_patterns_drop_files() {
    let config = Config { exclude: vec!["tests/".into()], ..Config::default() };
    with("rust", config, |p| assert!(p.files.iter().all(|f| !f.path.starts_with("tests/"))));
}

fn attribute<'h>(html: &'h str, name: &str) -> Vec<&'h str> {
    let key = format!(" {name}=\"");
    html.split(&key[..]).skip(1).map(|s| s.split('"').next().unwrap()).collect()
}

fn decode(s: &str) -> String {
    let mut out = vec![];
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next().unwrap(), bytes.next().unwrap()];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).unwrap(), 16).unwrap());
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn every_link_on_the_page_lands_somewhere() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for dir in ["tests/fixtures/rust", "tests/fixtures/web", "tests/fixtures/python", "tests/fixtures", "."] {
        let scan = scan::scan(&root.join(dir), &[]).unwrap();
        let project = Project::new(&scan, &Config::default(), dir.into()).unwrap();
        let html = render::render(&project, None);
        let body = html.split("<script>\n").next().unwrap();
        let unescape =
            |s: &str| s.replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
        let ids: Vec<String> = attribute(body, "id").into_iter().map(unescape).collect();
        let unique: HashSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "duplicate ids in {dir}");
        assert!(ids.iter().all(|i| !i.contains(char::is_whitespace)));
        let missing: BTreeSet<String> = attribute(body, "href")
            .into_iter()
            .filter_map(|h| h.strip_prefix('#'))
            .map(|h| decode(&unescape(h)))
            .filter(|h| !unique.contains(h))
            .collect();
        assert!(missing.is_empty(), "dead links in {dir}: {missing:?}");
    }
}

#[test]
fn output_is_reproducible() {
    let page = || with("web", Config::default(), |p| render::render(p, None));
    assert_eq!(page(), page());
}

#[test]
fn docs_cannot_inject_markup() {
    let html = with("rust", Config::default(), |p| render::render(p, None));
    assert!(html.contains("&lt;b&gt;markup&lt;/b&gt;"));
    assert!(!html.contains("<b>markup"));
    assert!(!html.contains("javascript:"));
    // An intra-doc link becomes a link to the item.
    assert!(html.contains("<a href=\"#src/store/mod.rs::Store::place\"><code>Store::place</code></a>"));
}

#[test]
fn source_links_use_the_template() {
    let html = with("rust", Config::default(), |p| render::render(p, Some("https://x.test/{path}#L{line}")));
    assert!(html.contains("href=\"https://x.test/src/main.rs#L6\""));
}

#[test]
fn hostile_input_is_survived() {
    let dir = std::env::temp_dir().join(format!("cyof-hostile-{}", std::process::id()));
    let odd = dir.join("a b");
    std::fs::create_dir_all(&odd).unwrap();
    std::fs::write(dir.join("deep.js"), format!("{}1{}", "f(".repeat(12_000), ")".repeat(12_000))).unwrap();
    std::fs::write(dir.join("nested.py"), format!("x = {}1{}", "(".repeat(4_000), ")".repeat(4_000))).unwrap();
    std::fs::write(dir.join("empty.rs"), "").unwrap();
    std::fs::write(dir.join("broken.html"), "<html><script>let a = {{{ ;</script><div class=\"").unwrap();
    std::fs::write(odd.join("ü&#.ts"), "export const é = 1; export const b = é;").unwrap();
    let scan = scan::scan(&dir, &[]);
    std::fs::remove_dir_all(&dir).unwrap();
    let scan = scan.unwrap();
    let project = Project::new(&scan, &Config::default(), "hostile".into()).unwrap();
    let html = render::render(&project, None);
    assert_eq!(project.files.len(), 5);
    assert!(project.files.iter().find(|f| f.path == "deep.js").unwrap().has_errors);
    assert!(html.contains("href=\"#a%20b/%C3%BC%26%23.ts::b\""));
}
