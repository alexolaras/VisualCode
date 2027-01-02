//! A map that follows its folder while files change.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use plat_engine::{Folder, LanguageServer, Live, Map, Sessions, State, Wish};
use plat_model::{LangId, NodeId, NodeKind};
use plat_store::{Saved, Store};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use common::{copy_folder, manifest, read, server, write};

/// What someone sees who looks at a map.
struct Window {
    root: PathBuf,
    shown: watch::Receiver<Option<(Arc<Map>, State)>>,
    wishes: mpsc::UnboundedSender<Wish>,
    work: JoinHandle<()>,
}

fn store(root: &Path) -> Store {
    let maps = root.with_file_name(format!("{}-maps", root.file_name().unwrap().display()));
    Store::new(&maps, root)
}

impl Window {
    /// Opens a folder, with the map that was saved about it.
    fn open(root: PathBuf, is_trusted: bool, server: fn(LangId) -> LanguageServer) -> Window {
        let servers = move |folder: &Folder| -> Vec<LanguageServer> {
            let langs = [LangId::TypeScript, LangId::CSharp].into_iter();
            langs.filter(|&lang| folder.sources_in(lang).next().is_some()).map(server).collect()
        };
        let folder = read(&root);
        let (store, servers) = (store(&root), Arc::new(servers));
        let wanted = servers(&folder);
        let map = Map::new(folder, wanted, &store.load().unwrap());
        let (sender, shown) = watch::channel(None);
        let show = move |map: Option<&Arc<Map>>, state: &State| {
            sender.send_modify(|shown: &mut Option<(Arc<Map>, State)>| {
                let map = map.or(shown.as_ref().map(|(map, _)| map)).unwrap().clone();
                *shown = Some((map, state.clone()));
            });
        };
        let (wishes, granted) = mpsc::unbounded_channel();
        let live = Live { map, servers, store: Some(store), is_trusted };
        let work = tokio::spawn(live.run(granted, show));
        Window { root, shown, wishes, work }
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn remove(&self, file: &str) {
        fs::remove_file(self.root.join(file)).unwrap();
    }

    fn map(&self) -> Arc<Map> {
        self.shown.borrow().as_ref().unwrap().0.clone()
    }

    async fn until(&mut self, what: &str, is_it: impl Fn(&Map, &State) -> bool) -> Arc<Map> {
        let is_it = |shown: &Option<(Arc<Map>, State)>| {
            shown.as_ref().is_some_and(|(map, it)| is_it(map, it))
        };
        let found = timeout(Duration::from_secs(60), self.shown.wait_for(is_it)).await;
        found.unwrap_or_else(|_| panic!("{what}")).unwrap().as_ref().unwrap().0.clone()
    }

    async fn settled(&mut self) -> Arc<Map> {
        self.until("it never settles", |_, state| state.is_settled).await
    }

    /// Ends the work, as if the window was closed.
    async fn close(self) {
        drop(self.wishes);
        timeout(Duration::from_secs(20), self.work).await.expect("it goes on and on").unwrap();
    }
}

/// How often each block uses another, by their names.
fn uses(map: &Map) -> BTreeMap<String, usize> {
    let name = |id: NodeId| map.graph().node(id).name.as_str();
    let mut uses = BTreeMap::new();
    for it in map.references() {
        *uses.entry(format!("{} -> {}", name(it.from), name(it.to))).or_default() += 1;
    }
    uses
}

fn blocks(map: &Map) -> Vec<String> {
    let nodes = map.graph().ids().map(|id| map.graph().node(id));
    nodes.filter(|it| it.kind != NodeKind::Group).map(|it| it.key.to_string()).collect()
}

const SHOP: [(&str, &str); 5] = [
    ("package.json", r#"{ "name": "shop" }"#),
    (
        "tsconfig.json",
        r#"{ "compilerOptions": { "module": "esnext", "moduleResolution": "bundler" } }"#,
    ),
    ("price.ts", "export const price = () => ({ net: 1 });\n"),
    ("total.ts", "import { price } from './price';\nexport const total = () => price();\n"),
    ("main.ts", "import { total } from './total';\nfunction main() { total().net; }\n"),
];

/// Nobody can ever run this.
fn broken(lang: LangId) -> LanguageServer {
    LanguageServer { lang, spec: plat_langs::server(lang, "no-such-program".into()), mapper: None }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocks_follow_without_any_server() {
    let root = write("live-untrusted", &SHOP);
    let mut window = Window::open(root.clone(), false, broken);
    window.until("nothing is shown", |_, state| !state.is_settled).await;
    window.write("price.ts", "export const price = () => 1;\nexport const tax = () => 2;\n");
    let has = |name: &'static str| move |map: &Map, _: &State| !map.find(name, 1).blocks.is_empty();
    window.until("`tax` never appears", has("tax")).await;
    window.write("deep/inside/new.ts", "export const deep = 1;");
    window.until("the new folder never appears", has("deep")).await;
    window.remove("main.ts");
    let map =
        window.until("`main` never goes", |map, _| map.find("main", 1).blocks.is_empty()).await;
    let (_, state) = window.shown.borrow().clone().unwrap();
    assert!(!state.is_settled && state.search.is_none(), "nobody may ask a server");
    assert!(map.health().missing.is_empty(), "so nothing has failed either");

    // From now on, servers may be asked. This one cannot be.
    window.wishes.send(Wish::Trust).unwrap();
    let map = window.settled().await;
    assert_eq!(map.health().missing.len(), 1, "{:?}", map.health().missing);
    window.write("price.ts", "export const price = () => 3;\n");
    window.until("`tax` never goes", |map, _| map.find("tax", 1).blocks.is_empty()).await;
    window.settled().await;
    let last = window.map();
    window.close().await;

    let again = Map::new(read(&root), vec![], &store(&root).load().unwrap());
    assert_eq!(blocks(&again), blocks(&last));
}

/// Nothing may be left of the past.
async fn compare_with_new(map: &Map, root: &Path, langs: &[LangId]) {
    let fresh =
        Map::new(read(root), langs.iter().copied().map(server).collect(), &Saved::default());
    let fresh = fresh.with_answers(&fresh.search(&Sessions::default(), langs, |_| {}).await);
    assert_eq!(blocks(map), blocks(&fresh));
    assert_eq!(uses(map), uses(&fresh));
    assert_eq!(map.health(), fresh.health());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs `cargo xtask servers`"]
async fn wires_follow_the_code() {
    let root = write("live", &SHOP);
    store(&root).save(&Saved::default()).unwrap();
    let mut window = Window::open(root.clone(), true, server);
    let first = window.settled().await;
    for wire in ["main -> total", "main.ts -> total", "total -> price"] {
        assert!(uses(&first).contains_key(wire), "{wire} in {:?}", uses(&first));
    }

    let uses_it = |what: &'static str, is_it: bool| {
        move |map: &Map, state: &State| uses(map).contains_key(what) == is_it && state.doubts == 0
    };
    // The function that `main` calls has another result now. The code of `main` is the same.
    window.write(
        "total.ts",
        "import { price } from './price';\nclass Sum { net = price().net; }\n\
         export const total = () => new Sum();\n",
    );
    let quick = window.until("no wire to `net`", uses_it("main -> net", true)).await;
    assert_eq!(quick.outdated(), [LangId::TypeScript], "this has to be quick");

    // Code often uses a file before that is there.
    window.write(
        "main.ts",
        "import { total } from './total';\nimport { tax } from './tax';\n\
         function main() { total(); tax(); }\n",
    );
    window.until("the wire to `net` stays", uses_it("main -> net", false)).await;
    window.write("tax.ts", "export const tax = () => 2;\n");
    window.until("no wire to `tax`", uses_it("main -> tax", true)).await;
    window.remove("tax.ts");
    window.remove("price.ts");
    window.until("the wire to `tax` stays", uses_it("main -> tax", false)).await;

    let settled = window.settled().await;
    compare_with_new(&settled, &root, &[LangId::TypeScript]).await;
    window.close().await;
    // There is nothing left to do the next time, so no server is needed.
    let mut window = Window::open(root, true, server);
    let again = window.until("nothing is shown", |_, _| true).await;
    assert_eq!(again.outdated(), []);
    assert_eq!(uses(&again), uses(&settled));
    window.close().await;
}

/// Most of what the server has to know for a quick answer is in files that nobody asks about.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs `cargo xtask servers`"]
async fn quick_answers_take_other_files_into_account() {
    let mut files = SHOP.to_vec();
    files.extend([
        ("root.ts", "export class Root { run() {} }\n"),
        ("base.ts", "import { Root } from './root';\nexport class Base extends Root {}\n"),
        ("deep.ts", "import { Base } from './base';\nexport class Deep extends Base {}\n"),
        ("left.ts", "export const left = () => ({ a: 1 });\n"),
        ("right.ts", "export const right = () => ({ b: 1 });\n"),
        (
            "both.ts",
            "import { left } from './left';\nimport { right } from './right';\n\
             function both() { left().same; right().same; }\n",
        ),
        ("alias.ts", "import { price } from '@/price';\nfunction alias() { price(); }\n"),
    ]);
    let root = write("live-quick", &files);
    store(&root).save(&Saved::default()).unwrap();
    let mut window = Window::open(root.clone(), true, server);
    window.settled().await;
    let count = |what: &'static str, times: usize| {
        move |map: &Map, state: &State| {
            // Once all files have been looked up, this is no quick answer any more.
            let is_quick = state.doubts == 0 && !state.is_settled && state.search.is_none();
            is_quick && uses(map).get(what).copied().unwrap_or_default() == times
        }
    };

    window.write(
        "deep.ts",
        "import { Base } from './base';\nexport class Deep extends Base { run() {} }\n",
    );
    window.until("it overrides nothing", count("run -> run", 1)).await;

    // Only one of them stays open while the server is asked about those who use them.
    window.write("left.ts", "class L { same = 1; }\nexport const left = () => new L();\n");
    window.write("right.ts", "class R { same = 1; }\nexport const right = () => new R();\n");
    window.until("one of the two is still the old one", count("both -> same", 2)).await;

    // Lines that move mean nothing to the map. But from now on, the server has to lead to others.
    let three = "export const one = () => 1;\nexport const two = () => 2;\n\
                 export const three = () => 3;\n";
    window.write("left.ts", three);
    window
        .until("`two` never appears", |map, state| {
            !map.find("two", 1).blocks.is_empty() && state.doubts == 0
        })
        .await;
    window.write("left.ts", &format!("// The first three.\n{three}"));
    let line =
        |map: &Map| map.positions(*map.find("two", 1).blocks.first()?).first().map(|it| it.line);
    window.until("the lines never move", |map, _| line(map) == Some(3)).await;
    window.write("both.ts", "import { two } from './left';\nfunction both() { two(); }\n");
    window.until("it leads to what was there before", count("both -> two", 1)).await;

    let has_lonely = |is_it: bool| {
        move |map: &Map, state: &State| {
            map.find("lonely", 1).blocks.is_empty() != is_it && state.doubts == 0
        }
    };
    window.write("lonely.ts", "export const lonely = 1;\n");
    window.until("the new file never appears", has_lonely(true)).await;
    window.remove("lonely.ts");
    window.until("the file never goes", has_lonely(false)).await;
    window.write("deep.ts", "export class Deep { run() {} }\n");
    window.until("it still overrides something", count("run -> run", 0)).await;

    // This changes what all code means, so nothing about it can be quick.
    assert!(!uses(&window.map()).contains_key("alias -> price"));
    let paths = r#""bundler", "paths": { "@/*": ["./*"] }"#;
    window.write("tsconfig.json", &SHOP[1].1.replace(r#""bundler""#, paths));
    let settled = window.settled().await;
    assert!(
        uses(&settled).contains_key("alias -> price"),
        "the server does not know the new rules"
    );
    compare_with_new(&settled, &root, &[LangId::TypeScript]).await;
    window.close().await;
}

/// Scripts for a web page often use each other without any import.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs `cargo xtask servers`"]
async fn files_without_a_project_belong_together() {
    let files = [
        ("price.js", "function price() { return 1; }\n"),
        ("total.js", "function total() { return price(); }\n"),
        ("main.js", "function main() { total(); }\n"),
    ];
    let root = write("live-scripts", &files);
    store(&root).save(&Saved::default()).unwrap();
    let mut window = Window::open(root.clone(), true, server);
    window.settled().await;
    let is_right = |map: &Map| {
        ["main -> total", "main -> price", "total -> price"]
            .map(|wire| uses(map).contains_key(wire))
            .iter()
            .all(|it| *it)
    };
    window.write("main.js", "function main() { total(); price(); }\n");
    window
        .until("only one of the files was open", |map, state| {
            is_right(map) && state.doubts == 0 && !state.is_settled && state.search.is_none()
        })
        .await;
    window.remove("price.js");
    window.write("main.js", "function main() { total(); }\nfunction price() {}\n");
    let moved = window.settled().await;
    compare_with_new(&moved, &root, &[LangId::TypeScript]).await;
    assert!(uses(&moved).contains_key("total -> price"));
    window.close().await;
}

/// What a program may do that rewrites half of the code.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs `cargo xtask servers`"]
async fn many_changes_in_a_row_end_well() {
    // Each file has some functions that call those of the next one.
    let code = |file: usize, functions: usize| {
        let next = (file + 1) % 30;
        let calls =
            |name| format!("export function f{name}() {{ next.f0(); next.f{name}?.(); }}\n");
        let functions: String = (0..functions).map(calls).collect();
        format!("import * as next from './file{next}';\n{functions}")
    };
    // Without a `tsconfig.json`, so that the server gets to know all files at once.
    let mut files = SHOP[..1].to_vec();
    let all: Vec<(String, String)> =
        (0..30).map(|file| (format!("file{file}.ts"), code(file, 3))).collect();
    files.extend(all.iter().map(|(file, code)| (file.as_str(), code.as_str())));
    let root = write("live-burst", &files);
    store(&root).save(&Saved::default()).unwrap();
    let mut window = Window::open(root.clone(), true, server);
    window.settled().await;
    for step in 0..60 {
        let file = step * 7 % 30;
        window.write(&format!("file{file}.ts"), &code(file, step % 11));
        // Often enough, answers about the last ones are on their way.
        tokio::time::sleep(Duration::from_millis(20 + (step as u64 * 37) % 200)).await;
    }
    window.remove("file7.ts");
    let last = "file23.ts";
    let text = fs::read_to_string(root.join(last)).unwrap() + "export const last = 1;\n";
    window.write(last, &text);
    let quick = window
        .until("the last change never shows", |map, state| {
            !map.find("last", 1).blocks.is_empty() && state.doubts == 0
        })
        .await;
    let settled = window.settled().await;
    assert_eq!(uses(&quick), uses(&settled));
    compare_with_new(&settled, &root, &[LangId::TypeScript]).await;
    window.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs `cargo xtask servers` and the .NET 10 SDK"]
async fn csharp_follows_as_well() {
    #[cfg(unix)]
    let before = left_behind();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("live-csharp");
    let _ = fs::remove_dir_all(&root);
    copy_folder(&manifest("fixtures/repos/csharp-mini"), &root);
    store(&root).save(&Saved::default()).unwrap();
    let mut window = Window::open(root.clone(), true, server);
    let first = window.settled().await;
    let uses_it = |what: &'static str| {
        move |map: &Map, state: &State| uses(map).contains_key(what) && state.doubts == 0
    };

    let order = fs::read_to_string(root.join("Core/Order.cs")).unwrap();
    let more = format!("{order}\nclass Twice {{ Order? order; }}\n");
    window.write("Core/Order.cs", &more);
    window.until("no wire in the same file", uses_it("order -> Order")).await;
    // The server loads its projects once. So it takes a new one to see another file.
    window.write("Core/Sale.cs", "namespace Shop;\nclass Sale { Twice? twice; }\n");
    window.until("no wire from a new file", uses_it("twice -> Twice")).await;

    let settled = window.settled().await;
    assert!(uses(&settled).len() >= uses(&first).len() + 2);
    compare_with_new(&settled, &root, &[LangId::TypeScript, LangId::CSharp]).await;
    window.close().await;
    #[cfg(unix)]
    for _ in 0..100 {
        if left_behind() == before {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    #[cfg(unix)]
    panic!("a server that was replaced has left its helper behind");
}

/// Programs of the C# server whose parent is gone. They would wait for it forever.
#[cfg(unix)]
fn left_behind() -> Vec<String> {
    let all =
        std::process::Command::new("ps").args(["-Ao", "pid=,ppid=,command="]).output().unwrap();
    let all = String::from_utf8_lossy(&all.stdout).into_owned();
    let is_left = |line: &&str| {
        line.contains("MSBuild.BuildHost") && line.split_whitespace().nth(1) == Some("1")
    };
    all.lines().filter(is_left).map(str::to_owned).collect()
}
