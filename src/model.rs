//! The language-neutral shape every extractor produces.
//!
//! Extraction is purely syntactic: a [`SourceFile`] only records what its own
//! text says. Turning names into links between files is the resolver's job.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Rust,
    JavaScript,
    TypeScript,
    Python,
    Html,
    Css,
}

impl Lang {
    pub fn from_path(path: &str) -> Option<Lang> {
        let ext = path.rsplit('/').next()?.rsplit_once('.')?.1;
        Some(match ext {
            "rs" => Lang::Rust,
            "js" | "jsx" | "mjs" | "cjs" => Lang::JavaScript,
            "ts" | "tsx" | "mts" | "cts" => Lang::TypeScript,
            "py" | "pyi" => Lang::Python,
            "html" | "htm" => Lang::Html,
            "css" => Lang::Css,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Lang::Rust => "Rust",
            Lang::JavaScript => "JavaScript",
            Lang::TypeScript => "TypeScript",
            Lang::Python => "Python",
            Lang::Html => "HTML",
            Lang::Css => "CSS",
        }
    }

    /// Languages that can refer to each other's items.
    pub fn family(self) -> u8 {
        match self {
            Lang::Rust => 0,
            Lang::Python => 1,
            Lang::JavaScript | Lang::TypeScript | Lang::Html | Lang::Css => 2,
        }
    }
}

/// Visibility as the language itself states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Vis {
    Public,
    /// Visible to part of the project: `pub(crate)`, `protected`, ...
    Restricted,
    Private,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Module,
    Function,
    Method,
    Struct,
    Enum,
    Union,
    Trait,
    Impl,
    Class,
    Interface,
    Type,
    Constant,
    Static,
    Variable,
    Macro,
    /// A CSS class, id, custom property or `@keyframes`.
    Style,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Module => "mod",
            Kind::Function => "fn",
            Kind::Method => "method",
            Kind::Struct => "struct",
            Kind::Enum => "enum",
            Kind::Union => "union",
            Kind::Trait => "trait",
            Kind::Impl => "impl",
            Kind::Class => "class",
            Kind::Interface => "interface",
            Kind::Type => "type",
            Kind::Constant => "const",
            Kind::Static => "static",
            Kind::Variable => "var",
            Kind::Macro => "macro",
            Kind::Style => "style",
        }
    }

    pub fn is_type(self) -> bool {
        matches!(
            self,
            Kind::Struct | Kind::Enum | Kind::Union | Kind::Trait | Kind::Class | Kind::Interface | Kind::Type
        )
    }
}

/// What is syntactically known about the type of an expression. Just enough to
/// follow `self.field.method()` and `let x = make(); x.method()`.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Unknown,
    /// A literal or builtin: its methods are never project items.
    External,
    SelfTy,
    Path(Vec<String>),
    Field(Box<Ty>, String),
    /// The result of calling a free path, e.g. `Config::load(..)`.
    Call(Vec<String>),
    /// The result of calling a method on something.
    MethodCall(Box<Ty>, String),
    /// A collection of something: `Vec<Foo>`, `Foo[]`, `list[Foo]`.
    List(Box<Ty>),
    /// What a loop over, or an index into, something yields.
    Elem(Box<Ty>),
    /// What `x.map(|it| ..)` passes on: an element, or the content of an
    /// `Option`, which is written as the content itself.
    Inner(Box<Ty>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    Call,
    Type,
    Value,
    Macro,
    Style,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RawTarget {
    Path(Vec<String>),
    Member(Ty, String),
    /// A relative file named by a string, e.g. `import("./page")`.
    File(String),
    /// A CSS name with its sigil: `.btn`, `#nav`, `--gap`, `@spin`.
    Style(String),
}

#[derive(Clone, Debug)]
pub struct RawRef {
    pub target: RawTarget,
    pub kind: RefKind,
    pub line: u32,
    /// Found where the parser cannot tell code from text (macro bodies), so it
    /// only counts if it names something in the project.
    pub tentative: bool,
}

/// One name brought into scope. `path` is language-shaped:
/// Rust `[a, b, C]`, JS `[spec, export]`, Python `[module, name]`.
#[derive(Clone, Debug)]
pub struct Binding {
    /// Local name; `*` for a glob, empty when nothing is bound.
    pub local: String,
    pub path: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Import {
    pub line: u32,
    pub end_line: u32,
    pub text: String,
    pub vis: Vis,
    pub bindings: Vec<Binding>,
    /// Enclosing inline module, if any.
    pub parent: Option<usize>,
}

#[derive(Clone, Debug)]
pub enum Export {
    Local { name: String, local: String },
    From { name: String, spec: String, source: String },
    Star { spec: String },
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub kind: Kind,
    pub vis: Vis,
    pub line: u32,
    pub end_line: u32,
    pub signature: String,
    pub doc: Option<String>,
    pub parent: Option<usize>,
    pub test: bool,
    pub refs: Vec<RawRef>,
    /// `use` declarations inside a function body.
    pub local_uses: Vec<Binding>,
    /// Supertypes: base classes, supertraits.
    pub bases: Vec<Vec<String>>,
    /// Return type of a callable, or the type of a value.
    pub ty: Ty,
    pub fields: Vec<(String, Ty)>,
    pub impl_of: Option<Ty>,
    pub impl_trait: Option<Vec<String>>,
    /// For `mod name;`: an explicit `#[path]`, or empty. `None` when inline.
    pub mod_file: Option<String>,
}

impl Item {
    pub fn new(name: impl Into<String>, kind: Kind, vis: Vis, line: u32, end_line: u32) -> Item {
        Item {
            name: name.into(),
            kind,
            vis,
            line,
            end_line,
            signature: String::new(),
            doc: None,
            parent: None,
            test: false,
            refs: vec![],
            local_uses: vec![],
            bases: vec![],
            ty: Ty::Unknown,
            fields: vec![],
            impl_of: None,
            impl_trait: None,
            mod_file: None,
        }
    }
}

/// What a stretch of a file is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    Imports,
    Public,
    Restricted,
    Private,
    /// Statements that run when the file is loaded.
    Code,
    Tests,
}

impl Section {
    pub const ALL: [Section; 6] =
        [Section::Imports, Section::Public, Section::Restricted, Section::Private, Section::Code, Section::Tests];

    pub fn label(self) -> &'static str {
        match self {
            Section::Imports => "imports",
            Section::Public => "public",
            Section::Restricted => "restricted",
            Section::Private => "private",
            Section::Code => "top-level code",
            Section::Tests => "tests",
        }
    }

    pub fn class(self) -> &'static str {
        match self {
            Section::Imports => "imp",
            Section::Public => "pub",
            Section::Restricted => "res",
            Section::Private => "prv",
            Section::Code => "code",
            Section::Tests => "test",
        }
    }
}

impl From<Vis> for Section {
    fn from(v: Vis) -> Section {
        match v {
            Vis::Public => Section::Public,
            Vis::Restricted => Section::Restricted,
            Vis::Private => Section::Private,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Segment {
    pub section: Section,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug)]
pub struct SourceFile {
    pub path: String,
    pub lang: Lang,
    pub lines: u32,
    pub doc: Option<String>,
    pub imports: Vec<Import>,
    pub items: Vec<Item>,
    pub exports: Vec<Export>,
    /// References made by top-level code.
    pub refs: Vec<RawRef>,
    pub test: bool,
    /// Line of Python's `if __name__ == "__main__"`.
    pub main_guard: Option<u32>,
    pub has_errors: bool,
    /// HTML that stands on its own, rather than a template or fragment.
    pub page: bool,
}

impl SourceFile {
    pub fn new(path: &str, lang: Lang, lines: u32) -> SourceFile {
        SourceFile {
            path: path.to_string(),
            lang,
            lines,
            doc: None,
            imports: vec![],
            items: vec![],
            exports: vec![],
            refs: vec![],
            test: is_test_path(path),
            main_guard: None,
            has_errors: false,
            page: false,
        }
    }

    pub fn children(&self, parent: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        (0..self.items.len()).filter(move |&i| self.items[i].parent == parent)
    }

    /// The file's composition in source order, adjacent runs merged.
    pub fn segments(&self) -> Vec<Segment> {
        let mut parts: Vec<(u32, u32, Section)> = vec![];
        for i in self.imports.iter().filter(|i| i.parent.is_none()) {
            let section = match i.vis {
                Vis::Private => Section::Imports,
                v => v.into(),
            };
            parts.push((i.line, i.end_line, section));
        }
        for i in self.items.iter().filter(|i| i.parent.is_none()) {
            let section = if i.test && !self.test { Section::Tests } else { i.vis.into() };
            parts.push((i.line, i.end_line, section));
        }
        // A reference only stands for code if no import or item covers its line.
        let covered: Vec<(u32, u32)> = parts.iter().map(|p| (p.0, p.1)).collect();
        for r in &self.refs {
            if !covered.iter().any(|&(a, b)| a <= r.line && r.line <= b) {
                parts.push((r.line, r.line, Section::Code));
            }
        }
        parts.sort_by_key(|p| (p.0, p.1));
        let mut out: Vec<Segment> = vec![];
        for (start, end, section) in parts {
            match out.last_mut() {
                Some(last) if last.section == section => last.end = last.end.max(end),
                _ => out.push(Segment { section, start, end }),
            }
        }
        out
    }
}

/// Test files, by the conventions of the languages' own test runners.
pub fn is_test_path(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let file = parts.pop().unwrap_or("");
    if parts.iter().any(|d| matches!(*d, "tests" | "test" | "__tests__" | "js_tests" | "benches")) {
        return true;
    }
    let stem = file.rsplit_once('.').map_or(file, |s| s.0);
    file == "conftest.py"
        || (file.ends_with(".py") && (stem.starts_with("test_") || stem.ends_with("_test")))
        || stem.ends_with(".test")
        || stem.ends_with(".spec")
}
