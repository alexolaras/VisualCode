use std::sync::LazyLock;

use plat_model::{CallFlavor, LangId, NodeKind, RefKind, TypeFlavor};
use tree_sitter::{Language, Query};

/// How to read a file. A language may need several.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Grammar {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    CSharp,
    /// Not a grammar of its own: the parts of a component are TypeScript or JavaScript.
    Vue,
}

impl Grammar {
    pub const ALL: [Grammar; 7] = [
        Grammar::Rust,
        Grammar::TypeScript,
        Grammar::Tsx,
        Grammar::JavaScript,
        Grammar::Python,
        Grammar::CSharp,
        Grammar::Vue,
    ];

    /// Picks the grammar for a file, or `None` if the file is not source code we read.
    pub fn for_path(path: &str) -> Option<Grammar> {
        let (_, extension) = path.rsplit_once('.')?;
        Some(match extension {
            "rs" => Grammar::Rust,
            "ts" | "mts" | "cts" => Grammar::TypeScript,
            "tsx" => Grammar::Tsx,
            "js" | "jsx" | "mjs" | "cjs" => Grammar::JavaScript,
            "py" | "pyi" => Grammar::Python,
            "cs" => Grammar::CSharp,
            "vue" => Grammar::Vue,
            _ => return None,
        })
    }

    pub fn lang(self) -> LangId {
        match self {
            Grammar::Rust => LangId::Rust,
            Grammar::TypeScript | Grammar::Tsx | Grammar::JavaScript | Grammar::Vue => {
                LangId::TypeScript
            }
            Grammar::Python => LangId::Python,
            Grammar::CSharp => LangId::CSharp,
        }
    }

    /// Loads the grammar now instead of on first use. That takes up to a third of a second.
    pub fn prepare(self) {
        self.syntax();
    }

    /// What tree-sitter needs to read it. `None` for Vue.
    pub(crate) fn syntax(self) -> Option<&'static Syntax> {
        const ECMA: &str = include_str!("../queries/ecma.scm");
        const TYPES: &str = include_str!("../queries/typescript.scm");
        const JSX: &str = include_str!("../queries/jsx.scm");
        // Comes last, because it takes what the others leave.
        const READS: &str = include_str!("../queries/ecma-reads.scm");

        static RUST: LazyLock<Syntax> = LazyLock::new(|| {
            Syntax::new(tree_sitter_rust::LANGUAGE, &[include_str!("../queries/rust.scm")])
        });
        static TYPESCRIPT: LazyLock<Syntax> = LazyLock::new(|| {
            Syntax::new(tree_sitter_typescript::LANGUAGE_TYPESCRIPT, &[ECMA, TYPES, READS])
        });
        static TSX: LazyLock<Syntax> = LazyLock::new(|| {
            Syntax::new(tree_sitter_typescript::LANGUAGE_TSX, &[ECMA, TYPES, JSX, READS])
        });
        static JAVASCRIPT: LazyLock<Syntax> = LazyLock::new(|| {
            let classes = include_str!("../queries/javascript.scm");
            Syntax::new(tree_sitter_javascript::LANGUAGE, &[ECMA, classes, JSX, READS])
        });
        static PYTHON: LazyLock<Syntax> = LazyLock::new(|| {
            Syntax::new(tree_sitter_python::LANGUAGE, &[include_str!("../queries/python.scm")])
        });
        static CSHARP: LazyLock<Syntax> = LazyLock::new(|| {
            Syntax::new(tree_sitter_c_sharp::LANGUAGE, &[include_str!("../queries/csharp.scm")])
        });
        Some(match self {
            Grammar::Rust => &RUST,
            Grammar::TypeScript => &TYPESCRIPT,
            Grammar::Tsx => &TSX,
            Grammar::JavaScript => &JAVASCRIPT,
            Grammar::Python => &PYTHON,
            Grammar::CSharp => &CSHARP,
            Grammar::Vue => return None,
        })
    }
}

/// What a capture name in a query file means.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Capture {
    Name,
    Decl(NodeKind),
    /// A function stored in an object literal. Counts only outside function bodies.
    Member,
    ImplScope,
    ImplTrait,
    ImplType,
    Ref(RefKind),
    Ignore,
    Alias,
    Module,
    Unused,
    /// Where a variable or parameter gets its name.
    Local,
    /// The arguments of a macro call.
    MacroTokens,
}

impl Capture {
    fn parse(name: &str) -> Option<Capture> {
        const FUNCTION: NodeKind = NodeKind::Callable(CallFlavor::Function);
        Some(match name {
            "name" => Capture::Name,
            "ignore" => Capture::Ignore,
            "alias" => Capture::Alias,
            "module" => Capture::Module,
            "local" => Capture::Local,
            "macro.tokens" => Capture::MacroTokens,
            "scope.impl" => Capture::ImplScope,
            "impl.trait" => Capture::ImplTrait,
            "impl.type" => Capture::ImplType,
            "decl.function" => Capture::Decl(FUNCTION),
            "decl.member" => Capture::Member,
            "decl.module" => Capture::Decl(NodeKind::Module),
            "decl.struct" => Capture::Decl(NodeKind::Type(TypeFlavor::Struct)),
            "decl.enum" => Capture::Decl(NodeKind::Type(TypeFlavor::Enum)),
            "decl.union" => Capture::Decl(NodeKind::Type(TypeFlavor::Union)),
            "decl.trait" => Capture::Decl(NodeKind::Type(TypeFlavor::Trait)),
            "decl.class" => Capture::Decl(NodeKind::Type(TypeFlavor::Class)),
            "decl.interface" => Capture::Decl(NodeKind::Type(TypeFlavor::Interface)),
            "decl.alias" => Capture::Decl(NodeKind::Type(TypeFlavor::Alias)),
            "decl.field" => Capture::Decl(NodeKind::Field),
            "decl.value" => Capture::Decl(NodeKind::Value),
            "decl.macro" => Capture::Decl(NodeKind::Macro),
            "ref.import" => Capture::Ref(RefKind::Import),
            "ref.call" => Capture::Ref(RefKind::Call),
            "ref.instantiate" => Capture::Ref(RefKind::Instantiate),
            "ref.render" => Capture::Ref(RefKind::Render),
            "ref.type" => Capture::Ref(RefKind::TypeUse),
            "ref.implements" => Capture::Ref(RefKind::Implements),
            "ref.extends" => Capture::Ref(RefKind::Extends),
            "ref.read" => Capture::Ref(RefKind::Read),
            "ref.write" => Capture::Ref(RefKind::Write),
            "ref.macro" => Capture::Ref(RefKind::Macro),
            "ref.decorate" => Capture::Ref(RefKind::Decorate),
            _ => return None,
        })
    }
}

/// A tree-sitter grammar with the query that finds what we need in its trees.
pub(crate) struct Syntax {
    pub(crate) language: Language,
    pub(crate) query: Query,
    captures: Vec<Capture>,
}

impl Syntax {
    /// The queries are part of the program, so a mistake in one is a bug that
    /// the tests must catch, not an error to handle at run time.
    fn new(language: impl Into<Language>, queries: &[&str]) -> Self {
        let language = language.into();
        let query = Query::new(&language, &queries.concat())
            .unwrap_or_else(|error| panic!("{:?} query: {error}", language.name()));
        let capture = |name: &&str| {
            // An underscore marks names that only a condition in the query needs.
            let known =
                if name.starts_with('_') { Some(Capture::Unused) } else { Capture::parse(name) };
            known.unwrap_or_else(|| panic!("no capture is called @{name}"))
        };
        let captures = query.capture_names().iter().map(capture).collect();
        Syntax { language, query, captures }
    }

    pub(crate) fn capture(&self, index: u32) -> Capture {
        self.captures[index as usize]
    }
}
