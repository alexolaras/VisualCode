//! The whole path with real servers: extract, ask, join.
//!
//! rust-analyzer belongs to the toolchain that `rust-toolchain.toml` asks for. `cargo xtask servers`
//! installs the other servers, so their tests run only on request:
//! `cargo test -p plat-langs -- --ignored`

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use camino::Utf8PathBuf;
use plat_langs::{Tour, VueMapper, is_tsconfig, roslyn_program, typescript_program};
use plat_lsp::{
    Answer, Batch, Change, Joined, Limits, RelPath, Server, ServerSpec, Workspace, join,
};
use plat_model::LangId;
use plat_syntax::{Grammar, SourceFile};

/// A project from `fixtures/repos` with a server looking at it.
struct Project {
    server: Server,
    files: HashMap<RelPath, SourceFile>,
}

impl Project {
    async fn open(
        name: &str,
        lang: LangId,
        spec: &ServerSpec,
        configure: impl Fn(&str) -> Option<String>,
    ) -> Self {
        // In a copy, because some servers leave files behind.
        let copy = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        if copy.exists() {
            fs::remove_dir_all(&copy).unwrap();
        }
        let mut paths = Vec::new();
        copy_folder(&manifest("../../fixtures/repos").join(name), &copy, &mut paths);

        let workspace = Workspace::new(&copy).unwrap();
        let server = Server::start(spec, workspace, Limits::default()).await.unwrap();
        let (mut files, mut changes) = (HashMap::new(), Vec::new());
        let (mut projects, mut configs) = (Vec::new(), Vec::new());
        for path in paths {
            let file = path.strip_prefix(&copy).unwrap().to_str().unwrap().replace('\\', "/");
            let text = fs::read_to_string(&path).unwrap();
            if let Some(grammar) = Grammar::for_path(&file) {
                files.insert(RelPath::new(file), SourceFile::parse(grammar, text));
            } else if file.ends_with(".csproj") {
                projects.push(RelPath::new(file));
            } else if is_tsconfig(&file) {
                let file = RelPath::new(file);
                if let Some(text) = configure(&text) {
                    changes.push(Change::Text { file: file.clone(), language: "jsonc", text });
                }
                configs.push(file);
            }
        }
        server.client().sync(changes).await;
        let on_disk: Vec<_> =
            files.iter().map(|(file, source)| (file, source.text.as_str())).collect();
        let projects: Vec<_> = projects.iter().collect();
        let mut tour = Tour::new(server.client(), lang, on_disk, &configs, &projects).await;
        let mut seen = 0;
        while let Some(files) = tour.next().await.unwrap() {
            seen += files.len();
        }
        assert_eq!(seen, files.len());
        drop(tour);
        Project { server, files }
    }

    /// Where each reference in a file leads, as `line name -> target`, without those that lead
    /// outside.
    async fn wires(&self, file: &str) -> Vec<String> {
        let (file, source) = self.files.get_key_value(file).unwrap();
        let answers = self.ask(file).await;
        let mut wires = Vec::new();
        let mentions =
            source.facts.sites.iter().zip(&answers).filter(|(site, _)| site.is_mention());
        for (site, answer) in mentions {
            let line = source.lines.utf8(site.span.start).line + 1;
            let follow = |target| match target {
                // The alias is in this file, so its answer is at hand.
                Joined::Alias(_, site) => self.targets(&answers[site as usize]),
                target => vec![target],
            };
            for target in self.targets(answer).into_iter().flat_map(follow) {
                let target = match target {
                    Joined::Decl(file, index) => {
                        let path = self.files[&file].facts.local_path(index);
                        let path = path.iter().map(ToString::to_string).collect::<String>();
                        format!("{file} {path}")
                    }
                    Joined::File(file) => file.to_string(),
                    // An import that leads to itself is one of something that is not there.
                    Joined::Alias(..) | Joined::Outside(_) => continue,
                };
                wires.push(format!("{line} {} -> {target}", site.span.of(&source.text)));
            }
        }
        wires
    }

    async fn ask(&self, file: &RelPath) -> Vec<Answer> {
        let source = &self.files[file];
        let start = |site: &plat_syntax::Site| source.lines.utf16(&source.text, site.span.start);
        let positions = source.facts.sites.iter().map(start).collect();
        let batch = Batch { file: file.clone(), content: source.content, positions };
        self.server.client().definitions(&batch).await.unwrap()
    }

    fn targets(&self, answer: &Answer) -> Vec<Joined> {
        match answer {
            Answer::Found(locations) => locations.iter().map(|at| join(at, &self.files)).collect(),
            Answer::NotFound => vec![],
            Answer::Failed(failure) => panic!("{failure}"),
        }
    }

    /// Another version of a file can be looked at without touching the disk. The semantic diff
    /// depends on that. So `wire`, found in `at`, must be gone while `file` has `new` in place
    /// of `old`.
    async fn depends_on(&mut self, wire: &str, at: &str, file: &str, old: &str, new: &str) {
        assert!(self.wires(at).await.iter().any(|it| it == wire), "{:#?}", self.wires(at).await);
        let file = RelPath::new(file);
        let before = self.files[&file].clone();
        let text = before.text.replace(old, new);
        assert_ne!(before.text, text);
        let grammar = Grammar::for_path(file.as_str()).unwrap();
        self.files.insert(file.clone(), SourceFile::parse(grammar, text.clone()));
        let language = plat_langs::language_id(file.as_str());
        let client = self.server.client().clone();
        client.sync([Change::Text { file: file.clone(), language, text }]).await;
        assert!(!self.wires(at).await.iter().any(|it| it == wire), "{:#?}", self.wires(at).await);

        client.sync([Change::Disk { file: file.clone(), text: before.text.clone() }]).await;
        self.files.insert(file, before);
        assert!(self.wires(at).await.iter().any(|it| it == wire), "{:#?}", self.wires(at).await);
    }

    fn path(&self, file: &str) -> Utf8PathBuf {
        self.server.client().workspace().path(&RelPath::new(file))
    }

    fn warnings(&self, lang: LangId) -> Vec<String> {
        plat_langs::explain(lang, &self.server.client().status().borrow().problems)
    }
}

fn manifest(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

fn copy_folder(from: &Path, to: &Path, files: &mut Vec<PathBuf>) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target, files);
        } else {
            fs::copy(entry.path(), &target).unwrap();
            files.push(target);
        }
    }
}

/// Where `cargo xtask servers` puts the language servers.
fn servers() -> Utf8PathBuf {
    let folder = Utf8PathBuf::try_from(manifest("../../servers").canonicalize().unwrap()).unwrap();
    // Not every program understands the mark that Windows puts on canonical paths.
    folder.as_str().strip_prefix(r"\\?\").unwrap_or(folder.as_str()).into()
}

#[tokio::test]
async fn rust() {
    let rustup = Command::new("rustup").args(["which", "rust-analyzer"]).output().unwrap();
    assert!(rustup.status.success(), "{}", String::from_utf8_lossy(&rustup.stderr));
    let program = String::from_utf8(rustup.stdout).unwrap().trim().into();
    let spec = plat_langs::server(LangId::Rust, program);
    let mut project = Project::open("rust-mini", LangId::Rust, &spec, |_| None).await;

    let expected = [
        "3 Shape -> src/shapes.rs Shape#",
        "3 Square -> src/shapes.rs Square#",
        "6 new -> src/shapes.rs Square#new().",
        // The next two are inside macro arguments.
        "7 area -> src/shapes.rs Square#[Shape]area().",
        "8 describe -> src/lib.rs describe().",
        "12 Shape -> src/shapes.rs Shape#",
        "13 area -> src/shapes.rs Shape#area().",
    ];
    assert_eq!(project.wires("src/lib.rs").await, expected);
    assert_eq!(project.warnings(LangId::Rust), [""; 0]);
    let helper = "17 helper -> src/shapes.rs helper().";
    project.depends_on(helper, "src/shapes.rs", "src/shapes.rs", "fn helper", "fn assistant").await;

    let client = project.server.client().clone();
    project.server.stop().await;
    assert!(client.ready().await.is_err(), "the connection ends with the process");
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers` and the .NET 10 SDK"]
async fn csharp() {
    let program = roslyn_program(&servers().join("roslyn"));
    let spec = plat_langs::server(LangId::CSharp, program.into());
    let mut project = Project::open("csharp-mini", LangId::CSharp, &spec, |_| None).await;

    let expected = [
        // The class has two parts, and is one block.
        "4 Order -> Core/Order.cs Shop/Order#",
        "4 Order -> Core/Order.Payment.cs Shop/Order#",
        "4 new -> Core/Order.cs Shop/Order#Order().",
        "5 order -> App/Program.cs Program#",
        "5 Add -> Core/Order.cs Shop/Order#Add().",
        "5 OrderLine -> Core/Order.cs Shop/OrderLine#",
        "6 order -> App/Program.cs Program#",
        "6 Pay -> Core/Order.Payment.cs Shop/Order#Pay().",
        "6 Discount -> Core/Pricing.cs Shop/Pricing/Discount#",
    ];
    assert_eq!(project.wires("App/Program.cs").await, expected);
    let expected = [
        "7 Audited -> Core/Audit/Receipt.cs Shop/Audit/AuditedAttribute#",
        "10 OrderLine -> Core/Order.cs Shop/OrderLine#",
        // A parameter is in the declaration that it belongs to.
        "12 id -> Core/Order.cs Shop/Order#",
        "14 this -> Core/Order.cs Shop/Order#",
        "16 OrderLine -> Core/Order.cs Shop/OrderLine#",
        "16 _lines -> Core/Order.cs Shop/Order#_lines.",
        "16 line -> Core/Order.cs Shop/Order#Add().",
        "18 Receipt -> Core/Audit/Receipt.cs Shop/Audit/`Receipt<>`#",
    ];
    assert_eq!(project.wires("Core/Order.cs").await, expected);
    let expected = [
        "1 IPriceRule -> Core/Pricing.cs Shop/Pricing/IPriceRule#",
        // Through the alias on the first line.
        "9 Rule -> Core/Pricing.cs Shop/Pricing/IPriceRule#",
        "11 _lines -> Core/Order.cs Shop/Order#_lines.",
        "11 rule -> Core/Order.Payment.cs Shop/Order#Pay().",
        "11 Apply -> Core/Pricing.cs Shop/Pricing/IPriceRule#Apply().",
        "11 line -> Core/Order.Payment.cs Shop/Order#Pay().",
        "11 Price -> Core/Order.cs Shop/OrderLine#Price.",
        "12 OnPaid -> Core/Order.cs Shop/Order#OnPaid().",
        "12 Receipt -> Core/Audit/Receipt.cs Shop/Audit/`Receipt<>`#",
        "12 total -> Core/Order.Payment.cs Shop/Order#Pay().",
        "13 total -> Core/Order.Payment.cs Shop/Order#Pay().",
        "13 Rounded -> Core/Pricing.cs Shop/Pricing/Money#Rounded().",
        "16 Receipt -> Core/Audit/Receipt.cs Shop/Audit/`Receipt<>`#",
        "16 Receipt -> Core/Audit/Receipt.cs Shop/Audit/Receipt#",
        "16 Print -> Core/Audit/Receipt.cs Shop/Audit/Receipt#Print().",
        "16 receipt -> Core/Order.Payment.cs Shop/Order#OnPaid().",
    ];
    assert_eq!(project.wires("Core/Order.Payment.cs").await, expected);
    // The compiler makes this class of the statements in `Program.cs`.
    assert_eq!(project.wires("App/About.cs").await, ["5 Program -> App/Program.cs Program#"]);
    // Nobody has restored the packages of this copy. The server must not do that on its own,
    // but has to say so.
    let warnings = project.warnings(LangId::CSharp);
    assert!(warnings.len() == 1 && warnings[0].ends_with("Run `dotnet restore`."), "{warnings:?}");
    assert!(!project.path("Core/obj/project.assets.json").exists());
    let rounded = "13 Rounded -> Core/Pricing.cs Shop/Pricing/Money#Rounded().";
    let (caller, callee) = ("Core/Order.Payment.cs", "Core/Pricing.cs");
    project.depends_on(rounded, caller, callee, "Rounded(", "Rounder(").await;
    project.server.stop().await;
}

#[tokio::test]
#[ignore = "needs `cargo xtask servers` and Node.js"]
async fn vue() {
    let packages = servers().join("node_modules");
    let mapper = VueMapper::new(packages.clone());
    let program = typescript_program(&packages);
    let mut spec = plat_langs::server(LangId::TypeScript, program.into());
    mapper.add_to(&mut spec);
    let configure = |text: &str| mapper.configure(text);
    let mut project = Project::open("vue-mini", LangId::TypeScript, &spec, configure).await;

    let expected = [
        "2 CartLine -> src/components/CartLine.vue",
        "3 OldButton -> src/components/OldButton.vue",
        "4 describe -> src/cart.ts describe().",
        "4 Item -> src/cart.ts Item#",
        "6 Item -> src/cart.ts Item#",
        "6 name -> src/cart.ts Item#name.",
        "9 items -> src/App.vue items=",
        "9 name -> src/cart.ts Item#name.",
        "14 CartLine -> src/components/CartLine.vue",
        "14 items -> src/App.vue items=",
        "14 describe -> src/cart.ts describe().",
        "14 item -> src/App.vue template().",
        "14 addOne -> src/App.vue addOne().",
        "15 old-button -> src/components/OldButton.vue",
        "15 addOne -> src/App.vue addOne().",
    ];
    assert_eq!(project.wires("src/App.vue").await, expected);
    assert_eq!(
        project.wires("src/main.ts").await,
        ["1 App -> src/App.vue", "3 App -> src/App.vue"]
    );
    let expected = [
        "2 remove -> src/components/CartLine.vue remove().",
        "8 emit -> src/components/CartLine.vue emit=",
    ];
    assert_eq!(project.wires("src/components/CartLine.vue").await, expected);
    let describe = "14 describe -> src/cart.ts describe().";
    project
        .depends_on(describe, "src/App.vue", "src/cart.ts", "function describe", "function explain")
        .await;
    project.server.stop().await;
}
