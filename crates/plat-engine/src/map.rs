use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

use plat_lsp::RelPath;
use plat_model::{H128, LangId, NodeId, Tile};
use plat_store::Saved;

use crate::code::{Excerpt, Position, code, positions};
use crate::doubts::Doubts;
use crate::find::{Found, Names};
use crate::groups::{self, is_outgrown};
use crate::relations::{Relations, relations};
use crate::scene::untidy;
use crate::setup::setup;
use crate::trace::trace;
use crate::{
    Answers, Folder, Graph, Health, LanguageServer, Links, Places, Progress, Reference, Sessions,
    Traced, references, scene, wires,
};

/// The map of a folder, with the wires that are known so far and a place for every block.
///
/// A map never changes. Whatever adds to it makes a new one, so the old one can still be shown.
pub struct Map {
    code: Arc<Code>,
    graph: Arc<Graph>,
    links: Arc<Links>,
    /// The links that lead from one block to another.
    references: Vec<Reference>,
    places: Places,
    tiles: Vec<Tile>,
    /// Only once someone looks for a name.
    names: OnceLock<Names>,
}

/// What does not change as long as nobody reads the folder again.
struct Code {
    folder: Arc<Folder>,
    servers: Vec<LanguageServer>,
    /// What each server would find now. See [`setup`].
    setups: BTreeMap<LangId, H128>,
}

impl Map {
    /// `servers` are those for the languages in the folder. None of them is started yet.
    pub fn new(folder: Folder, servers: Vec<LanguageServer>, saved: &Saved) -> Map {
        let code = Code::new(Arc::new(folder), servers);
        Map::recall(Arc::new(code), saved, &Links::default())
    }

    /// The same map after something in the folder has changed, and the references that may lead
    /// somewhere else now. `None` if that makes no difference to the map.
    ///
    /// All blocks are right at once, and nothing that was there moves. Wires stay as far as they
    /// most likely still hold.
    pub(crate) fn updated(
        &self,
        folder: Arc<Folder>,
        servers: Vec<LanguageServer>,
    ) -> Option<(Map, Doubts)> {
        let code = Code::new(folder, servers);
        if code.setups == self.code.setups && code.folder.has_same_files(self.folder()) {
            return None;
        }
        let blocks = self.places.saved(&self.graph);
        let saved = Saved { blocks, ..Saved::default() };
        let (graph, nodes) = groups::recall(Graph::new(&code.folder), &saved);
        let links = self.links.followed(self.folder(), &code.folder, &nodes);
        let places = Places::recall(&saved, &graph, &nodes);
        let doubts = Doubts::new(self.folder(), &self.graph, &self.links, &code.folder);
        let map = Map::draw(Arc::new(code), Arc::new(graph), Arc::new(links), places).settled();
        Some((map, doubts))
    }

    /// `before` has what is not saved about earlier searches.
    fn recall(code: Arc<Code>, saved: &Saved, before: &Links) -> Map {
        let (graph, nodes) = groups::recall(Graph::new(&code.folder), saved);
        let links = Links::recall(saved, &code.folder, &nodes).with_failures_of(before);
        let places = Places::recall(saved, &graph, &nodes);
        Map::draw(code, Arc::new(graph), Arc::new(links), places)
    }

    fn draw(code: Arc<Code>, graph: Arc<Graph>, links: Arc<Links>, places: Places) -> Map {
        let references = references(&code.folder, &graph, &links);
        let tiles = scene(&graph, &wires(&graph, &references), &places);
        Map { tiles, code, graph, links, references, places, names: OnceLock::new() }
    }

    pub fn folder(&self) -> &Arc<Folder> {
        &self.code.folder
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    /// What is known about where the references in the code lead, without those that stay inside of
    /// a block. In an order that does not vary.
    pub fn references(&self) -> &[Reference] {
        &self.references
    }

    /// The languages that can be searched.
    pub fn langs(&self) -> Vec<LangId> {
        self.code.setups.keys().copied().collect()
    }

    /// One for each container, before those inside it.
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// The blocks whose names fit what someone typed, but at most `limit` of them.
    pub fn find(&self, query: &str, limit: usize) -> Found {
        let names = self.names.get_or_init(|| Names::new(&self.graph));
        names.find(&self.graph, &self.references, query, limit)
    }

    /// What uses a block, and what it uses.
    pub fn relations(&self, id: NodeId) -> Relations {
        relations(&self.graph, &self.references, id)
    }

    /// The wires between a block, or anything inside it, and all that is outside of it, on their
    /// whole way.
    pub fn trace(&self, id: NodeId) -> Vec<Traced> {
        trace(&self.graph, &self.references, &self.tiles, id)
    }

    /// Where a block is in the code: one place in each file that has some of it. Packages, folders,
    /// namespaces and groups have none.
    pub fn positions(&self, id: NodeId) -> Vec<Position> {
        positions(self.folder(), &self.graph, id)
    }

    /// The code of some blocks, as it was when the folder was read.
    pub fn code(&self, ids: &[NodeId]) -> Vec<Vec<Excerpt>> {
        code(self.folder(), &self.graph, ids)
    }

    pub fn health(&self) -> Health {
        Health::check(self.folder(), &self.links)
    }

    /// The languages that have to be searched because something is new, or did not work before.
    pub fn outdated(&self) -> Vec<LangId> {
        let langs = self.code.setups.keys().copied();
        langs.filter(|&lang| !self.is_complete(lang) || self.links.has_gaps(lang)).collect()
    }

    /// Whether the files in a language are what its server has seen. That is also so if there are
    /// none.
    fn is_complete(&self, lang: LangId) -> bool {
        let Code { folder, setups, .. } = &*self.code;
        setups.get(&lang).is_none_or(|setup| self.links.is_complete(folder, lang, *setup))
    }

    /// Whether nobody has ever tried to search some of the languages.
    pub(crate) fn is_new(&self) -> bool {
        self.code.setups.keys().any(|&lang| !self.links.was_searched(lang))
    }

    /// Whether two maps show the same version of the folder, so that answers about one are also
    /// right for the other.
    pub(crate) fn has_same_code(&self, other: &Map) -> bool {
        Arc::ptr_eq(&self.code, &other.code)
    }

    /// Whether two maps depend on the same things besides the source files, such as the packages
    /// that are installed.
    pub(crate) fn has_same_setups(&self, other: &Map) -> bool {
        self.code.setups == other.code.setups
    }

    /// Asks the servers for some languages where all references lead. Those in `sessions` are used
    /// if they run already.
    ///
    /// Servers may run code from the folder, so the user must have agreed to that.
    pub async fn search(
        &self,
        sessions: &Sessions,
        langs: &[LangId],
        progress: impl Fn(Progress) + Sync,
    ) -> Answers {
        let servers = self.servers().filter(|(server, _)| langs.contains(&server.lang));
        let servers: Vec<_> = servers.collect();
        let answers = sessions.ask(self.folder(), &servers, None, progress).await;
        answers.with_overrides(&self.folder().sources, |_, _| vec![])
    }

    /// The same for the references in some files.
    pub(crate) async fn look_up(&self, sessions: &Sessions, files: &BTreeSet<RelPath>) -> Answers {
        let servers: Vec<_> = self.servers().collect();
        let answers = sessions.ask(self.folder(), &servers, Some(files), |_| {}).await;
        let mut origins: HashMap<NodeId, Vec<(&RelPath, u32)>> = HashMap::new();
        for (id, file, decl) in self.graph.origins() {
            origins.entry(id).or_default().extend(decl.map(|decl| (file, decl)));
        }
        answers.with_overrides(&self.folder().sources, |file, site| {
            let targets = self.links.targets(file, site as u32).iter();
            targets.flat_map(|(_, to)| origins.get(to).cloned().unwrap_or_default()).collect()
        })
    }

    fn servers(&self) -> impl Iterator<Item = (&LanguageServer, H128)> {
        let Code { servers, setups, .. } = &*self.code;
        servers.iter().map(|server| (server, setups[&server.lang]))
    }

    /// The same map with answers about some files.
    pub(crate) fn amended(&self, answers: &Answers) -> Map {
        let links = Arc::new(self.links.amended(self.folder(), &self.graph, answers));
        Map::draw(self.code.clone(), self.graph.clone(), links, self.places.clone())
    }

    /// The same map with what a search has found.
    pub fn with_answers(&self, answers: &Answers) -> Map {
        let Code { folder, setups, .. } = &*self.code;
        let links = Arc::new(self.links.renewed(folder, &self.graph, answers, setups));
        Map::draw(self.code.clone(), self.graph.clone(), links, self.places.clone()).settled()
    }

    /// Blocks stay where they are from now on. Without its wires, nobody knows a good place for a
    /// new block, so those have to wait until their language has been searched.
    fn settled(self) -> Map {
        let complete = HashMap::from(LangId::ALL.map(|lang| (lang, self.is_complete(lang))));
        let is_final = |id| complete[&self.graph.node(id).key.lang];
        let places = self.places.renewed(&self.tiles, is_final);
        Map { places, ..self }
    }

    /// The same, although not all files have been looked up since the last change. That is enough to
    /// know the wires of a new block.
    pub(crate) fn settled_for_now(self) -> Map {
        let is_looked_up = |lang| {
            let mut files = self.folder().sources_in(lang);
            self.links.is_known(lang) && files.all(|(file, _)| self.links.has_file(file))
        };
        let is_final = HashMap::from(LangId::ALL.map(|lang| (lang, is_looked_up(lang))));
        let is_final = |id| is_final[&self.graph.node(id).key.lang];
        let places = self.places.renewed(&self.tiles, is_final);
        Map { places, ..self }
    }

    /// The containers that have become hard to read, because blocks kept their places while the
    /// code changed.
    pub fn untidy(&self) -> Vec<NodeId> {
        let mut untidy = untidy(&self.tiles);
        untidy.extend(self.graph.ids().filter(|&id| is_outgrown(&self.graph, id)));
        untidy.sort_unstable();
        untidy.dedup();
        untidy
    }

    /// The same map with the contents of these containers laid out anew, and with new groups in
    /// those that need them.
    pub fn tidied(&self, containers: &[NodeId]) -> Map {
        let mut saved = self.saved();
        for &container in containers {
            groups::forget(&mut saved, &self.graph, container);
        }
        Map::recall(self.code.clone(), &saved, &self.links).settled()
    }

    /// What [`Map::new`] needs to show the same map again.
    pub fn saved(&self) -> Saved {
        let (files, searches) = self.links.saved(&self.code.folder);
        Saved { blocks: self.places.saved(&self.graph), files, searches }
    }
}

impl Code {
    fn new(folder: Arc<Folder>, servers: Vec<LanguageServer>) -> Code {
        let setups = servers.iter().map(|server| (server.lang, setup(&folder, server))).collect();
        Code { folder, servers, setups }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use plat_model::{NodeKind, TileWire};
    use plat_store::Store;
    use proptest::prelude::*;

    use super::*;
    use crate::Relation;

    /// A folder with code that tests can change, and the file for its map.
    struct Project {
        home: PathBuf,
        langs: &'static [LangId],
    }

    impl Project {
        fn new(test: &str, langs: &'static [LangId], files: &[(&str, &str)]) -> Project {
            let home = std::env::temp_dir().join(format!("plat-map-{}-{test}", std::process::id()));
            let _ = fs::remove_dir_all(&home);
            let project = Project { home, langs };
            files.iter().for_each(|(file, text)| project.write(file, text));
            project
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.home.join("code").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn remove(&self, file: &str) {
            fs::remove_file(self.home.join("code").join(file)).unwrap();
        }

        fn store(&self) -> Store {
            Store::new(&self.home.join("maps"), &self.home.join("code"))
        }

        /// Starts the program and opens the folder.
        fn open(&self) -> Map {
            self.map(&self.store().load().unwrap())
        }

        fn map(&self, saved: &Saved) -> Map {
            let folder = Folder::read(&self.home.join("code"), self.langs).unwrap();
            let server = |&lang| LanguageServer {
                lang,
                spec: plat_langs::server(lang, "no-such-program".into()),
                mapper: None,
            };
            Map::new(folder, self.langs.iter().map(server).collect(), saved)
        }

        /// Searches what has to be searched, and saves the result.
        fn search(&self, map: &Map) -> Map {
            let map = map.with_answers(&Answers::by_name(map.folder(), &map.outdated()));
            self.store().save(&map.saved()).unwrap();
            map
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.home);
        }
    }

    /// Where each block is in its container, by its key.
    fn positions(map: &Map) -> BTreeMap<String, (i32, i32)> {
        let blocks = map.tiles.iter().flat_map(|tile| &tile.blocks);
        let key = |id| map.graph.node(id).key.to_string();
        blocks.map(|block| (key(block.id), (block.x, block.y))).collect()
    }

    /// Everything about the wires that does not depend on where the blocks are.
    fn wires(map: &Map) -> Vec<(String, String, u32)> {
        let name = |tile: &Tile, block: Option<u32>| {
            Some(map.graph.node(tile.blocks[block? as usize].id).key.to_string())
        };
        // Without those that only go on with these in the containers around their ends.
        let ends = |tile: &Tile| -> Vec<_> {
            let wires = tile.wires.iter();
            let ends =
                |wire: &TileWire| Some((name(tile, wire.from)?, name(tile, wire.to)?, wire.count));
            wires.filter_map(ends).collect()
        };
        map.tiles.iter().flat_map(ends).collect()
    }

    const TS: &[LangId] = &[LangId::TypeScript];
    const BOTH: &[LangId] = &[LangId::TypeScript, LangId::CSharp];

    /// Three files that call each other in a row.
    const SHOP: [(&str, &str); 4] = [
        ("package.json", r#"{ "name": "shop" }"#),
        ("main.ts", "function main() { total(); print(); }"),
        ("total.ts", "function total() { return price(); }\nfunction print() {}"),
        ("price.ts", "function price() { return 1; }"),
    ];

    #[test]
    fn a_map_opens_the_way_it_was() {
        let project = Project::new("again", TS, &SHOP);
        let first = project.open();
        assert_eq!(first.outdated(), TS);
        assert_eq!(wires(&first), []);
        assert_eq!(first.saved().blocks[1].place, None, "a place without wires is not for long");
        let first = project.search(&first);
        assert_eq!(wires(&first).len(), 2);

        let again = project.open();
        assert_eq!(again.outdated(), []);
        assert_eq!(again.tiles, first.tiles);
        assert_eq!(again.health(), first.health());
        assert_eq!(again.saved(), first.saved());
        // Asking again anyway changes nothing.
        let answers = Answers::by_name(again.folder(), TS);
        assert_eq!(again.with_answers(&answers).tiles, first.tiles);
    }

    /// Every block with a signature, by name.
    fn signatures(map: &Map) -> BTreeMap<&str, &str> {
        let blocks = map.tiles.iter().flat_map(|tile| &tile.blocks);
        let blocks = blocks.filter(|block| !block.signature.is_empty());
        blocks.map(|block| (block.name.as_str(), block.signature.as_str())).collect()
    }

    #[test]
    fn blocks_have_the_signatures_of_their_declarations() {
        let code = "
            export function load(id: string): number;
            export function load(id: number, again: boolean): number;
            export function load(id: any) { return 1 }
            export type Size = { width: number };
            export type Id = string | number;
            const plain = 4;";
        let project = Project::new("signatures", &[LangId::TypeScript], &[("a.ts", code)]);
        let map = project.open();
        // Several overloads share one block. What `Size` consists of is inside it.
        let expected =
            [("Id", "= string | number"), ("load", "(id: string): number"), ("width", ": number")];
        assert_eq!(signatures(&map), expected.into());

        // They do not change how large blocks are, or where.
        let places = |map: &Map| -> Vec<_> {
            let blocks = map.tiles.iter().flat_map(|tile| &tile.blocks);
            blocks.map(|block| (block.x, block.y, block.width, block.height)).collect()
        };
        let before = places(&map);
        project.write("a.ts", &code.replace("id: string", "id: Record<string, string>"));
        let map = project.open();
        assert_eq!(signatures(&map)["load"], "(id: Record<string, string>): number");
        assert_eq!(places(&map), before);
    }

    #[test]
    fn blocks_in_groups_keep_their_signatures() {
        let function = |index| format!("export function f{index}(a{index}: number) {{}}\n");
        let code: String = (0..100).map(function).collect();
        let project = Project::new("grouped", &[LangId::TypeScript], &[("a.ts", &code)]);
        let map = project.open();
        assert!(map.graph.ids().any(|id| map.graph.node(id).kind == NodeKind::Group));
        let signatures = signatures(&map);
        assert_eq!(signatures.len(), 100);
        assert_eq!(signatures["f73"], "(a73: number)");
    }

    #[test]
    fn blocks_know_their_code() {
        let files = [
            (
                "a.ts",
                "// Sizes.\n\nexport function size(a: string): number;\nexport function size(a: any) {\n  return a;\n}\n",
            ),
            ("start.ts", "run();\n"),
            ("Shop/Shop.csproj", "<Project />"),
            ("Shop/Order.cs", "namespace Shop;\n\npublic partial class Order { }\n"),
            (
                "Shop/Order.More.cs",
                "namespace Shop\n{\n    /// More.\n    partial class Order;\n}\n",
            ),
        ];
        let project = Project::new("code", BOTH, &files);
        let map = project.open();
        let names = ["size", "start.ts", "Order", "Shop"];
        let ids = names.map(|name| map.find(name, 1).blocks[0]);
        let show = |Excerpt { file, line, pieces }: &Excerpt| {
            let code: String = pieces.iter().map(|piece| piece.text.as_str()).collect();
            format!("{file}:{line} {code}")
        };
        let code = map.code(&ids);
        let code: Vec<Vec<String>> =
            code.iter().map(|excerpts| excerpts.iter().map(show).collect()).collect();
        let expected: [&[&str]; 4] = [
            // Both overloads.
            &[
                "a.ts:3 export function size(a: string): number;",
                "a.ts:4 export function size(a: any) {\n  return a;\n}",
            ],
            // A file with nothing but statements.
            &["start.ts:1 run();"],
            // Two parts, from different files.
            &[
                "Shop/Order.More.cs:3 /// More.\npartial class Order;",
                "Shop/Order.cs:3 public partial class Order { }",
            ],
            &[],
        ];
        assert_eq!(code, expected);

        let show = |Position { file, line, column }: &Position| format!("{file}:{line}:{column}");
        let positions = ids.map(|id| map.positions(id).iter().map(show).collect::<Vec<_>>());
        let expected: [&[&str]; 4] = [
            &["a.ts:3:17"],
            &["start.ts:1:1"],
            &["Shop/Order.cs:3:22", "Shop/Order.More.cs:4:19"],
            &[],
        ];
        assert_eq!(positions, expected);

        // The code belongs to the map. What happens to the file later changes nothing.
        project.write("start.ts", "stop();");
        assert_eq!(map.code(&ids[1..2])[0], map.code(&ids)[1]);
    }

    #[test]
    fn a_block_shows_its_references_on_their_whole_way() {
        let project = Project::new("trace", TS, &SHOP);
        let map = project.search(&project.open());
        let trace = |name: &str| -> Vec<(String, String, u32, bool)> {
            let id = map.find(name, 1).blocks[0];
            let show = |Traced { scope, wire, count, is_in }: Traced| {
                let tile = map.tiles.iter().find(|tile| tile.id == scope).unwrap();
                let TileWire { from, to, .. } = tile.wires[wire as usize];
                let name = |end: Option<u32>| match end {
                    Some(block) => tile.blocks[block as usize].name.to_string(),
                    None => "outside".into(),
                };
                let scope = map.graph.node(scope).name.to_string();
                (scope, format!("{} -> {}", name(from), name(to)), count, is_in)
            };
            map.trace(id).into_iter().map(show).collect()
        };
        let step = |scope: &str, wire: &str, is_in| (scope.into(), wire.into(), 1, is_in);
        let into = [
            step("shop", "main.ts -> total.ts", true),
            step("main.ts", "main -> outside", true),
            step("total.ts", "outside -> total", true),
        ];
        let out_of = [
            step("shop", "total.ts -> price.ts", false),
            step("price.ts", "outside -> price", false),
            step("total.ts", "total -> outside", false),
        ];
        let (mut found, mut expected) = (trace("total"), [into, out_of].concat());
        found.sort();
        expected.sort();
        assert_eq!(found, expected);
        // The same wire also has the call to `print`. For the whole file, both count.
        assert!(trace("total.ts").contains(&(
            "shop".into(),
            "main.ts -> total.ts".into(),
            2,
            true
        )));
    }

    /// Both scopes compute the point on their own.
    #[test]
    fn a_wire_goes_on_exactly_where_it_passes_through_a_container() {
        let project = Project::new("pins", TS, &SHOP);
        let map = project.search(&project.open());
        let mut pins = 0;
        for tile in &map.tiles {
            let mut blocks = map.tiles.iter().flat_map(|around| &around.blocks);
            let Some(block) = blocks.find(|block| block.id == tile.id) else { continue };
            for wire in &tile.wires {
                let side = match (wire.from, wire.to) {
                    (None, Some(_)) => 0,
                    (Some(_), None) => block.width,
                    _ => continue,
                };
                // Wires begin at either end.
                let last = tile.lines[wire.line as usize];
                let line = |&at: &u32| tile.lines[at as usize].before;
                let first = std::iter::successors(Some(wire.line), line).last().unwrap();
                let first = tile.lines[first as usize];
                let place = |[x, y]: [i32; 2]| {
                    let fine = f64::from(plat_model::TileLine::FINE);
                    let on_map = |start: f64, at: i32| start + tile.scale * f64::from(at) / fine;
                    (on_map(tile.x, x), on_map(tile.y, y))
                };
                let side = f64::from(block.x + side);
                let height = f64::from(block.y + block.height / 2);
                let ends = [[first.ends[0], first.ends[1]], [last.ends[2], last.ends[3]]];
                let is_there =
                    |(x, y): (f64, f64)| (x - side).abs() < tile.scale && (y - height).abs() < 1e-6;
                assert!(ends.map(place).into_iter().any(is_there), "{}: {wire:?}", block.name);
                pins += 1;
            }
        }
        assert!(pins > 4, "{pins}");
    }

    #[test]
    fn a_change_moves_nothing_that_was_there() {
        let project = Project::new("change", TS, &SHOP);
        let before = positions(&project.search(&project.open()));

        project.write("total.ts", "function total() { return price() + tax(); }");
        project.write("tax.ts", "function tax() { return 2; }");
        let changed = project.open();
        assert_eq!(changed.outdated(), TS);
        // What the other files refer to is known, as far as it is still there.
        let total = "typescript:shop:`total.ts`/".to_string();
        assert_eq!(wires(&changed), [("typescript:shop:`main.ts`/".into(), total, 1)]);

        for map in [&changed, &project.search(&changed), &project.open()] {
            let after = positions(map);
            for (key, at) in before.iter().filter(|(key, _)| !key.contains("print")) {
                assert_eq!(after.get(key), Some(at), "{key} has moved");
            }
        }
        // Nothing but places is left of the past.
        let (kept, fresh) = (project.open(), project.map(&Saved::default()));
        let fresh = fresh.with_answers(&Answers::by_name(fresh.folder(), TS));
        assert_eq!(kept.outdated(), []);
        assert_eq!(wires(&kept), wires(&fresh));
        assert_eq!(kept.health(), fresh.health());
    }

    impl Project {
        /// What a running map does first after something has changed.
        fn follow(&self, map: &Map) -> Option<(Map, Doubts)> {
            let folder = Arc::new(map.folder().read_again().unwrap());
            map.updated(folder, map.code.servers.clone())
        }
    }

    /// Looks up the files in doubt, as far as names are enough for that.
    fn look_up(map: &Map, doubts: &Doubts) -> Map {
        let langs: Vec<LangId> = map.langs();
        let mut answers = Answers::by_name(map.folder(), &langs);
        answers
            .by_file
            .retain(|file, _| doubts.changed.contains(file) || doubts.users.contains(file));
        map.amended(&answers).settled_for_now()
    }

    fn keys(map: &Map) -> BTreeMap<String, u32> {
        let node = |id| map.graph.node(id);
        map.graph.ids().map(|id| (node(id).key.to_string(), node(id).lines)).collect()
    }

    #[test]
    fn a_map_follows_its_folder() {
        let project = Project::new("follow", TS, &SHOP);
        let first = project.search(&project.open());
        assert!(project.follow(&first).is_none(), "nothing has happened");
        project.write("README.md", "Hello");
        assert!(project.follow(&first).is_none(), "nothing of interest");

        // A new function in the middle of a call. Whatever is around it still holds.
        project.write(
            "total.ts",
            "function total() { return tax() + price(); }\nfunction print() {}\nfunction tax() {}",
        );
        let (map, doubts) = project.follow(&first).unwrap();
        assert_eq!(map.outdated(), TS);
        assert_eq!(wires(&map), wires(&first));
        assert_eq!(keys(&map).len(), keys(&first).len() + 1);
        assert_eq!(doubts.changed, BTreeSet::from([RelPath::new("total.ts")]));
        // It calls `total`, which is different now.
        assert_eq!(doubts.users, BTreeSet::from([RelPath::new("main.ts")]));
        let map = look_up(&map, &doubts);
        let (before, after) = (positions(&first), positions(&map));
        for (key, at) in &before {
            assert_eq!(after.get(key), Some(at), "{key} has moved");
        }
        assert_eq!(wires(&map).len(), wires(&first).len() + 1, "{:?}", wires(&map));
        assert_eq!(map.outdated(), TS, "nobody has looked at the other files");
        let saved = map.saved().blocks;
        let tax = saved.iter().find(|block| block.key.contains("tax")).unwrap();
        assert!(tax.place.is_some(), "more wires will not move it");
        // What is new stays where it is once that is done.
        let settled = map.with_answers(&Answers::by_name(map.folder(), TS));
        assert_eq!(settled.outdated(), []);
        assert_eq!(settled.tiles, map.tiles);
        // And when the program starts again.
        assert_eq!(project.map(&settled.saved()).tiles, map.tiles);
    }

    #[test]
    fn formatting_changes_nothing_on_the_map() {
        let project = Project::new("format", TS, &SHOP);
        let first = project.search(&project.open());
        project.write(
            "main.ts",
            "// The start.\n\nfunction main() { total(); // Why.\n print(  ) ; }",
        );
        let (map, doubts) = project.follow(&first).unwrap();
        assert_eq!(doubts, Doubts::default());
        assert_eq!(map.outdated(), []);
        assert_eq!((wires(&map), map.health()), (wires(&first), first.health()));
        assert_eq!(positions(&map), positions(&first));
        let main = map.find("main", 1).blocks[0];
        assert_eq!(map.positions(main)[0].line, 3, "but it is somewhere else in the file");
    }

    #[test]
    fn a_new_search_is_needed_if_more_than_the_code_has_changed() {
        let project = Project::new("more", TS, &SHOP);
        let first = project.search(&project.open());
        project.write("node_modules/react/package.json", "{}");
        let (map, doubts) = project.follow(&first).unwrap();
        assert_eq!((map.outdated(), doubts), (TS.to_vec(), Doubts::default()));
        assert_eq!(map.tiles, first.tiles);
        project.remove("price.ts");
        let (map, doubts) = project.follow(&map).unwrap();
        assert_eq!(doubts.changed, BTreeSet::new());
        assert_eq!(doubts.users, BTreeSet::from([RelPath::new("total.ts")]));
        assert_eq!(wires(&look_up(&map, &doubts)).len(), 1);

        // Nothing leads to this one. But what it was in the way of may come to light.
        project.remove("main.ts");
        let (map, doubts) = project.follow(&first).unwrap();
        assert_eq!((map.outdated(), doubts.changed), (TS.to_vec(), BTreeSet::new()));
        // Likewise, this one may take the place of another.
        project.write("more.ts", "");
        let (map, doubts) = project.follow(&project.search(&map)).unwrap();
        assert_eq!(look_up(&map, &doubts).outdated(), TS);
    }

    /// Something that happens to one of a few files.
    #[derive(Clone, Debug)]
    enum Edit {
        /// Now it has functions with these numbers, each with calls of some others.
        Write(Vec<(u8, Vec<u8>)>),
        /// The same code with a comment in front of it.
        Comment,
        Remove,
    }

    fn edits() -> impl Strategy<Value = Vec<(u8, Edit)>> {
        let calls = prop::collection::vec(0..12u8, 0..4);
        let code = prop::collection::btree_map(0..12u8, calls, 0..5);
        let edit = prop_oneof![
            6 => code.prop_map(|code| Edit::Write(code.into_iter().collect())),
            1 => Just(Edit::Comment),
            2 => Just(Edit::Remove),
        ];
        prop::collection::vec((0..6u8, edit), 1..12)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        /// The rule that all of this depends on.
        #[test]
        fn after_any_changes_a_map_is_as_good_as_a_new_one(edits in edits(), which: u64) {
            let project = Project::new(&format!("any-{which}"), TS, &SHOP);
            let mut map = project.search(&project.open());
            let mut doubts = Doubts::default();
            for (step, (file, edit)) in edits.into_iter().enumerate() {
                // Folders come and go as well.
                let file = format!("{}f{file}.ts", ["", "a/", "b/c/"][usize::from(file) % 3]);
                let path = project.home.join("code").join(&file);
                match edit {
                    Edit::Write(functions) => {
                        let function = |(name, calls): &(u8, Vec<u8>)| {
                            let calls: String = calls.iter().map(|it| format!("n{it}(); ")).collect();
                            format!("function n{name}() {{ {calls}}}\n")
                        };
                        project.write(&file, &functions.iter().map(function).collect::<String>());
                    }
                    Edit::Comment => {
                        let text = fs::read_to_string(&path).unwrap_or_default();
                        project.write(&file, &format!("// More.\n{text}"));
                    }
                    Edit::Remove => drop(fs::remove_file(&path)),
                }
                if let Some((updated, more)) = project.follow(&map) {
                    doubts.extend(more);
                    map = updated;
                }
                let fresh = project.map(&Saved::default());
                prop_assert_eq!(keys(&map), keys(&fresh));
                // Now and then, the next change comes before anyone has looked anything up.
                if step % 3 == 2 {
                    continue;
                }
                let answers = Answers::by_name(map.folder(), TS);
                let fresh = fresh.with_answers(&answers);
                let quick = look_up(&map, &doubts);
                prop_assert_eq!(wires(&quick), wires(&fresh));
                if step % 2 == 0 {
                    map = quick;
                    doubts = Doubts::default();
                    continue;
                }
                let settled = map.with_answers(&answers);
                prop_assert_eq!(settled.outdated(), []);
                prop_assert_eq!(wires(&settled), wires(&fresh));
                prop_assert_eq!(settled.health(), fresh.health());
                prop_assert_eq!(&project.map(&settled.saved()).tiles, &settled.tiles);
                map = settled;
                doubts = Doubts::default();
            }
        }
    }

    #[test]
    fn anything_that_may_change_the_answers_leads_to_a_new_search() {
        let project = Project::new("setup", TS, &SHOP);
        let settle = || drop(project.search(&project.open()));
        settle();
        project.write("README.md", "Hello");
        assert_eq!(project.open().outdated(), []);

        let changes: [(&str, &str); 6] = [
            ("package.json", r#"{ "name": "shop", "type": "module" }"#),
            ("tsconfig.json", "{}"),
            ("node_modules/.package-lock.json", "{}"),
            ("node_modules/react/package.json", "{}"),
            ("more.ts", ""),
            ("price.ts", "function price() { return 2; }"),
        ];
        for (file, text) in changes {
            project.write(file, text);
            assert_eq!(project.open().outdated(), TS, "{file}");
            settle();
            assert_eq!(project.open().outdated(), [], "{file}");
        }
        project.remove("more.ts");
        assert_eq!(project.open().outdated(), TS, "a file is gone");
    }

    #[test]
    fn only_the_language_that_has_changed_is_searched() {
        let mut files = SHOP.to_vec();
        files.push(("Api/Api.csproj", "<Project />"));
        files.push(("Api/Order.cs", "class Order { void Add() { Check(); } void Check() {} }"));
        let project = Project::new("languages", BOTH, &files);
        assert_eq!(project.open().outdated(), BOTH);
        let all = wires(&project.search(&project.open()));
        assert_eq!(all.len(), 3);

        project.write("Directory.Build.props", "<Project />");
        let changed = project.open();
        assert_eq!(changed.outdated(), [LangId::CSharp]);
        assert_eq!(wires(&changed), all, "the old ones, until there are new ones");
        assert_eq!(wires(&project.search(&changed)), all);
    }

    #[test]
    fn if_a_server_fails_what_is_known_stays() {
        let mut files = SHOP.to_vec();
        files.push(("Api/Api.csproj", "<Project />"));
        files.push(("Api/Order.cs", "class Order { void Add() { Check(); } void Check() {} }"));
        let project = Project::new("fails", BOTH, &files);
        let fail = |map: &Map| {
            let mut answers = Answers::by_name(map.folder(), TS);
            answers.failures.push((LangId::CSharp, crate::ResolveError::NoProject));
            let map = map.with_answers(&answers);
            project.store().save(&map.saved()).unwrap();
            map
        };

        // Without wires, the places of C# blocks are not worth keeping. All others are.
        let failed = fail(&project.open());
        assert!(failed.health().missing[0].starts_with("There are no wires for C#"));
        let places = |map: &Map| -> BTreeMap<String, bool> {
            let blocks = map.saved().blocks.into_iter().skip(1);
            blocks.map(|block| (block.key, block.place.is_some())).collect()
        };
        assert!(places(&failed).iter().all(|(key, placed)| *placed == key.starts_with("types")));
        assert_eq!(project.open().outdated(), [LangId::CSharp]);

        // The second time, there are some.
        let worked = project.search(&project.open());
        assert!(places(&worked).values().all(|placed| *placed));
        let failed = fail(&worked);
        assert!(failed.health().missing[0].starts_with("The wires for C# may be out of date"));
        assert_eq!(failed.tiles, worked.tiles);
        let tidied = failed.tidied(&[NodeId::WORKSPACE]);
        assert_eq!(tidied.health(), failed.health());
        assert_eq!(wires(&tidied), wires(&failed));
    }

    #[test]
    fn old_wires_stay_only_if_something_is_missing_that_was_there() {
        let order = "class Order { void Add() { Check(); } void Check() {} }";
        let project = Project::new(
            "lacks",
            &[LangId::CSharp],
            &[("Api/Api.csproj", "<Project />"), ("Api/Order.cs", order)],
        );
        let lacks = |map: &Map, lacking: Option<&str>| {
            let mut answers = Answers::by_name(map.folder(), &[LangId::CSharp]).forgotten();
            let problem = |name| format!("Project /{name}.csproj has unresolved dependencies");
            answers.problems = vec![(LangId::CSharp, lacking.map(problem).into_iter().collect())];
            // It has to be known the next time as well.
            project.map(&map.with_answers(&answers).saved())
        };
        let old = "Files that have not changed still have their old wires.";
        let has_old = |map: &Map| map.health().missing.iter().any(|reason| reason == old);
        let first = project.search(&project.open());
        assert_eq!(wires(&first).len(), 1);

        // What the server says counts.
        let empty = lacks(&first, None);
        assert_eq!((wires(&empty), has_old(&empty)), (vec![], false));
        // Unless it cannot know better.
        let kept = lacks(&first, Some("Api"));
        assert_eq!((wires(&kept), has_old(&kept)), (wires(&first), true));
        assert_eq!(kept.health().resolved, first.health().resolved);
        assert_eq!(kept.health().missing.len(), 2);
        // The wires are still from the time before, however often it says so.
        let kept = lacks(&kept, Some("Api"));
        assert_eq!((wires(&kept), has_old(&kept)), (wires(&first), true));
        let empty = lacks(&kept, None);
        assert_eq!((wires(&empty), has_old(&empty)), (vec![], false));

        // If nothing more is missing than before, there is a reason that they are gone.
        let mut answers = Answers::by_name(first.folder(), &[LangId::CSharp]);
        let problem = "Project /Api.csproj has unresolved dependencies".to_owned();
        answers.problems = vec![(LangId::CSharp, vec![problem])];
        let lacking = first.with_answers(&answers);
        assert_eq!((wires(&lacking).len(), has_old(&lacking)), (1, false));
        let empty = lacks(&lacking, Some("Api"));
        assert_eq!((wires(&empty), has_old(&empty)), (vec![], false));
        let kept = lacks(&lacking, Some("Core"));
        assert_eq!((wires(&kept).len(), has_old(&kept)), (1, true));
    }

    #[test]
    fn blocks_get_their_place_back_when_they_return() {
        let project = Project::new("branches", TS, &SHOP);
        let before = positions(&project.search(&project.open()));
        project.remove("price.ts");
        project.write("total.ts", "");
        assert_eq!(positions(&project.search(&project.open())).len(), before.len() - 4);
        // In the meantime, others come and go as well.
        project.write("later.ts", "function later() { total(); }");
        project.search(&project.open());
        project.remove("later.ts");
        for (file, text) in SHOP {
            project.write(file, text);
        }
        assert_eq!(positions(&project.search(&project.open())), before);
    }

    #[test]
    fn places_of_missing_blocks_are_forgotten_in_the_end() {
        let project = Project::new("forgotten", TS, &SHOP);
        project.search(&project.open());
        project.remove("price.ts");
        let saved = project.search(&project.open()).saved();
        let gone = |saved: &Saved| saved.blocks.iter().filter(|block| block.gone.is_some()).count();
        assert_eq!(gone(&saved), 2, "the file and its function");
        for (days, left) in [(80, 2), (100, 0)] {
            let mut later = saved.clone();
            later.blocks.iter_mut().for_each(|block| block.gone = block.gone.map(|day| day - days));
            assert_eq!(gone(&project.map(&later).saved()), left, "after {days} days");
        }
    }

    /// A package with a single folder is shown without that folder around the files.
    #[test]
    fn files_stay_where_they_are_when_their_folder_appears() {
        let inside = SHOP.map(|(file, text)| match file {
            "package.json" => (file.to_owned(), text),
            _ => (format!("src/{file}"), text),
        });
        let inside = inside.each_ref().map(|(file, text)| (file.as_str(), *text));
        let project = Project::new("folder", TS, &inside);
        project.search(&project.open());
        // From here on, a new layout would be a different one.
        project.write("src/total.ts", "function total() { return tax(); } function print() {}");
        project.write("src/tax.ts", "function tax() { return price(); }");
        let grown = project.search(&project.open());
        let before = positions(&grown);
        assert_ne!(before, positions(&grown.tidied(&[NodeId(1)])));
        assert!(!before.contains_key("typescript:shop:src/"));

        project.write("scripts/build.ts", "function build() {}");
        let changed = positions(&project.search(&project.open()));
        assert!(changed.contains_key("typescript:shop:src/"));
        assert!(before.iter().skip(1).all(|(key, at)| changed.get(key) == Some(at)));

        project.remove("scripts/build.ts");
        assert_eq!(positions(&project.search(&project.open())), before);
    }

    /// Two rows of functions, each of which calls the one opposite. Later, each calls the one at the
    /// other end.
    #[test]
    fn a_map_can_be_tidied_up() {
        const COUNT: usize = 12;
        let text = |to: fn(usize) -> usize| -> String {
            let calls = (0..COUNT).map(|i| format!("function a{i}() {{ b{}(); }}\n", to(i)));
            calls.chain((0..COUNT).map(|i| format!("function b{i}() {{}}\n"))).collect()
        };
        let project = Project::new("tidy", TS, &[("rows.ts", &text(|i| i))]);
        let straight = project.search(&project.open());
        assert_eq!(straight.untidy(), []);
        project.write("rows.ts", &text(|i| COUNT - 1 - i));
        let crossed = project.search(&project.open());
        let untidy = crossed.untidy();
        assert_eq!(untidy.len(), 1);

        let tidied = crossed.tidied(&untidy);
        assert_eq!(tidied.untidy(), []);
        assert_eq!(wires(&tidied), wires(&crossed));
        project.store().save(&tidied.saved()).unwrap();
        assert_eq!(project.open().tiles, tidied.tiles);
    }

    /// `getA` to `getZ` for `get`, and so on. Each function calls the one for the next verb.
    fn alphabets(verbs: &[&str]) -> String {
        let mut text = String::new();
        for (index, verb) in verbs.iter().enumerate() {
            for letter in 'A'..='Z' {
                let call = verbs.get(index + 1).map(|next| format!("{next}{letter}();"));
                let call = call.unwrap_or_default();
                text.push_str(&format!("function {verb}{letter}() {{ {call} }}\n"));
            }
        }
        text
    }

    /// The names of the groups on a map, and how many blocks each of them has.
    fn groups(map: &Map) -> Vec<(&str, usize)> {
        let nodes = map.graph.ids().map(|id| (id, map.graph.node(id)));
        let groups = nodes.filter(|(_, node)| node.kind == NodeKind::Group);
        groups.map(|(id, node)| (node.name.as_str(), map.graph.children(id).len())).collect()
    }

    #[test]
    fn many_blocks_get_groups_that_stay_the_same() {
        let text = alphabets(&["draw", "get", "set"]);
        let project = Project::new("groups", TS, &[("all.ts", &text)]);
        let first = project.search(&project.open());
        let all = [("draw… functions", 26), ("get… functions", 26), ("set… functions", 26)];
        assert_eq!(groups(&first), all);
        assert_eq!(groups(&project.map(&Saved::default())), all, "with or without wires");
        let calls: Vec<u32> = wires(&first).into_iter().map(|(.., count)| count).collect();
        assert_eq!(calls, [26, 26], "one wire from each group to the next");
        assert_eq!(first.untidy(), []);
        assert_eq!(project.open().tiles, first.tiles);

        // New blocks join a group if they fit in one.
        let before = positions(&first);
        project.write("all.ts", &format!("{text}function getMore() {{}}\nfunction clear() {{}}"));
        let more = project.search(&project.open());
        assert_eq!(groups(&more), [all[0], ("get… functions", 27), all[2]]);
        let after = positions(&more);
        assert_eq!(after.len(), before.len() + 2);
        assert!(before.iter().all(|(key, at)| after.get(key) == Some(at)));

        // Now that all calls lead the other way, a new layout would turn everything around.
        let text = alphabets(&["set", "get", "draw"]);
        project.write("all.ts", &text);
        let turned = project.search(&project.open());
        assert_eq!(positions(&turned), before);
        assert_ne!(positions(&turned.tidied(&all_containers(&turned))), before);
        // A group that is empty for a while comes back to where it was.
        project.write("all.ts", &alphabets(&["set", "draw"]));
        assert_eq!(groups(&project.search(&project.open())), [all[0], all[2]]);
        project.write("all.ts", &text);
        let back = project.search(&project.open());
        assert_eq!(groups(&back), all);
        assert_eq!(positions(&back), before);
    }

    fn all_containers(map: &Map) -> Vec<NodeId> {
        map.tiles.iter().map(|tile| tile.id).collect()
    }

    #[test]
    fn a_container_that_grows_or_shrinks_gets_other_groups_only_on_request() {
        let project = Project::new("outgrown", TS, &[("all.ts", &alphabets(&["get", "set"]))]);
        let before = positions(&project.search(&project.open()));
        project.write("all.ts", &alphabets(&["get", "set", "draw"]));
        let grown = project.search(&project.open());
        assert_eq!(groups(&grown), []);
        let after = positions(&grown);
        assert!(before.iter().all(|(key, at)| after.get(key) == Some(at)));

        let tidy = |map: &Map| {
            let file = map.graph.block(&RelPath::new("all.ts"), None).unwrap();
            assert_eq!(map.untidy(), [file]);
            let tidied = map.tidied(&map.untidy());
            assert_eq!(tidied.untidy(), []);
            assert_eq!(tidied.health(), map.health());
            assert_eq!(tidied.outdated(), []);
            project.store().save(&tidied.saved()).unwrap();
            assert_eq!(project.open().tiles, tidied.tiles);
            tidied
        };
        assert_eq!(groups(&tidy(&grown)).len(), 3);

        project.write("all.ts", &alphabets(&["get"]));
        let shrunk = project.search(&project.open());
        assert_eq!(groups(&shrunk), [("get… functions", 26)]);
        assert_eq!(groups(&tidy(&shrunk)), []);
        // The groups from before are not remembered.
        project.write("all.ts", &alphabets(&["get", "set", "draw"]));
        assert_eq!(groups(&project.search(&project.open())), []);
    }

    /// As in [`files_stay_where_they_are_when_their_folder_appears`].
    #[test]
    fn groups_stay_the_same_when_a_folder_appears_around_them() {
        let project = Project::new("groups-folder", TS, &[SHOP[0]]);
        // Three files for each letter. One half of the alphabet calls the other.
        let write = |from: char, to: char| {
            for (from, to) in (from..).zip(to..).take(13) {
                for more in ['a', 'b', 'c'] {
                    let text = format!("function {from}{more}() {{ {to}{more}(); }}");
                    project.write(&format!("src/{from}{more}.ts"), &text);
                    project.write(
                        &format!("src/{to}{more}.ts"),
                        &format!("function {to}{more}() {{}}"),
                    );
                }
            }
            project.search(&project.open())
        };
        write('a', 'n');
        let first = write('n', 'a');
        assert_eq!(groups(&first), [("A–M files", 39), ("N–Z files", 39)]);
        assert_ne!(positions(&first.tidied(&all_containers(&first))), positions(&first));
        let contents = |map: &Map, id| {
            let tile = map.tiles.iter().find(|tile| tile.id == id).unwrap();
            let block = |block: &plat_model::TileBlock| (block.name.clone(), block.x, block.y);
            tile.blocks.iter().map(block).collect::<Vec<_>>()
        };
        let group = |map: &Map| {
            let mut ids = map.graph.ids();
            ids.find(|&id| map.graph.node(id).kind == NodeKind::Group).unwrap()
        };

        project.write("scripts/build.ts", "");
        let changed = project.search(&project.open());
        assert_eq!(groups(&changed), groups(&first));
        let [before, after] = [&first, &changed].map(|map| {
            let group = group(map);
            (contents(map, group), contents(map, map.graph.container(NodeId(group.0 + 2)).unwrap()))
        });
        assert_eq!(before, after);
    }

    /// What a query finds, as `kind name`.
    fn found(map: &Map, query: &str) -> Vec<String> {
        let Found { blocks, total } = map.find(query, 100);
        assert_eq!(blocks.len(), total);
        let title = |&id: &NodeId| format!("{} {}", map.graph.kind(id), map.graph.node(id).name);
        blocks.iter().map(title).collect()
    }

    #[test]
    fn blocks_are_found_by_name() {
        let app = "
            class App {
                render() { this.renderMenu(); }
                renderMenu() { getURL(); }
                #secret = 1;
            }
            enum Theme { Light, Cart }
            function cartOf() {}
            function appRender() { return new Theme(); }";
        let tools = "
            function render() {}
            function prerender() {}
            function get_url() {}
            function getURL() {}
            function theme() {}
            function main() { getURL(); }";
        let project = Project::new(
            "find",
            TS,
            &[
                ("package.json", r#"{ "name": "@my/shop" }"#),
                ("ui/App.tsx", app),
                ("tools/render.ts", tools),
                ("tools/cart.ts", ""),
            ],
        );
        let map = project.search(&project.open());

        // The whole name, then its start, then words in it, then anything else.
        assert_eq!(
            found(&map, "render"),
            [
                "function render",
                "method render",
                "file render.ts",
                "method renderMenu",
                "function appRender",
                "function prerender",
            ]
        );
        assert_eq!(found(&map, "menu"), ["method renderMenu"]);
        assert_eq!(found(&map, "rm"), ["method renderMenu"]);
        assert_eq!(found(&map, "RENDER MENU"), ["method renderMenu"]);
        // Whoever types capitals or underscores means them.
        assert_eq!(found(&map, "geturl"), ["function getURL", "function get_url"]);
        assert_eq!(found(&map, "get_url"), ["function get_url", "function getURL"]);
        assert_eq!(found(&map, "theme"), ["enum Theme", "function theme"], "it is used more");
        assert_eq!(found(&map, "Theme"), ["enum Theme", "function theme"]);
        assert_eq!(found(&map, "app"), ["class App", "file App.tsx", "function appRender"]);
        // With a container, in any order.
        for query in ["App.render", "render app", "App/render()", "app › render"] {
            let expected = ["method render", "function appRender", "method renderMenu"];
            assert_eq!(found(&map, query), expected, "{query}");
        }
        assert_eq!(found(&map, "tools render")[..2], ["function render", "file render.ts"]);
        assert_eq!(found(&map, "App.tsx")[0], "file App.tsx");
        assert_eq!(found(&map, "Theme.Light"), ["member Light"]);
        assert_eq!(found(&map, "#secret"), ["property #secret"]);
        assert_eq!(found(&map, "shop"), ["package @my/shop"]);
        assert_eq!(found(&map, "my"), ["package @my/shop"]);
        // Fields come after whatever else fits as well.
        assert_eq!(found(&map, "cart"), ["file cart.ts", "member Cart", "function cartOf"]);
        for query in ["", " ", "...", "nowhere", "nowhere.render", "ools.render"] {
            assert_eq!(found(&map, query), Vec::<String>::new(), "{query:?}");
        }

        let first = map.find("render", 2);
        assert_eq!((first.blocks.len(), first.total), (2, 6));
    }

    /// The only block with a name.
    fn block(map: &Map, name: &str) -> NodeId {
        let ids: Vec<_> = map.graph.ids().filter(|&id| map.graph.node(id).name == name).collect();
        assert_eq!(ids.len(), 1, "{name}");
        ids[0]
    }

    /// The blocks that use another one, and those that it uses, as `name xcount: ends`.
    fn related(map: &Map, id: NodeId) -> [Vec<String>; 2] {
        let name = |id: NodeId| map.graph.node(id).name.as_str();
        let line = |relation: &Relation| {
            let ends: Vec<&str> = relation.ends.iter().map(|&end| name(end)).collect();
            format!("{} x{}: {}", name(relation.other), relation.count(), ends.join(" "))
        };
        let Relations { used_by, uses, .. } = map.relations(id);
        [used_by, uses].map(|relations| relations.iter().map(line).collect())
    }

    #[test]
    fn a_block_knows_what_uses_it_and_what_it_uses() {
        let cart = "
            import { price } from './price';
            interface Priced {}
            function sum(a: Priced, b: Priced) {}
            class Cart implements Priced {
                check() { price(); return new Cart(); }
                total() { this.check(); return price() + price(); }
            }";
        let main = "
            import { Cart } from './cart';
            function main() { new Cart().total(); }";
        let price = "function price() { return price(); }";
        let files = [SHOP[0], ("cart.ts", cart), ("main.ts", main), ("price.ts", price)];
        let project = Project::new("relations", TS, &files);
        let map = project.open();
        assert_eq!(map.relations(block(&map, "price")), Relations::default());
        let map = project.search(&map);
        let relations = |name| related(&map, block(&map, name));

        // Calls before imports, and most calls first. That it calls itself is nobody's business.
        let users = ["total x2: price", "check x1: price", "cart.ts x1: price"];
        assert_eq!(relations("price"), [users.map(String::from).to_vec(), vec![]]);
        let [users, used] = relations("total");
        assert_eq!(users, ["main x1: total"]);
        assert_eq!(used, ["price x2: total", "check x1: total"]);
        // The types behind an interface are not its users.
        assert_eq!(relations("Priced")[0], ["sum x2: Priced"]);
        assert_eq!(map.relations(block(&map, "Priced")).behind[0].other, block(&map, "Cart"));
        // What is inside a container counts as a part of it, and stays out of the lists.
        let [users, used] = relations("Cart");
        assert_eq!(users, ["main x2: Cart total", "main.ts x1: Cart"]);
        assert_eq!(used, ["Priced x1: Cart", "price x3: total check"]);
        assert_eq!(relations("check")[1], ["Cart x1: check", "price x1: check"]);
        assert_eq!(relations("shop"), [vec![], Vec::<String>::new()]);
    }

    #[test]
    fn reads_and_writes_count_like_calls() {
        let files = [
            SHOP[0],
            ("save.ts", "export function save() {}\nexport const LIMITS = { depth: { most: 3 } };"),
            ("form.ts", "class Form { static open() {} close() {} title = ''; }"),
            (
                "main.ts",
                "const actions = { run: save };
                 function limit() { return LIMITS.depth.most + LIMITS?.depth; }
                 function rename(form) { form.title = form.title + 1; Form.open(); }
                 function start() { register(Form); LIMITS.toString(); }
                 const current = new Form();
                 function end() { current.close(); }",
            ),
        ];
        let project = Project::new("reads", TS, &files);
        let map = project.search(&project.open());
        let users = |name| {
            let kinds = |relation: &Relation| {
                let user = &map.graph.node(relation.other).name;
                format!("{user} {:?}", relation.kinds)
            };
            let relations = map.relations(block(&map, name)).used_by;
            relations.iter().map(kinds).collect::<Vec<_>>()
        };
        assert_eq!(users("save"), ["actions {Read: 1}"], "a function that is passed on");
        // Each of the names leads to the variable, but the code mentions it only twice.
        assert_eq!(users("LIMITS"), ["limit {Read: 2}", "start {Read: 1}"]);
        assert_eq!(users("title"), ["rename {Read: 1, Write: 1}"]);
        assert_eq!(users("open"), ["rename {Call: 1}"]);
        // With what happens to its contents. Calling one of those does not use it in any other way.
        let users_of_form = [
            "rename {Call: 1, Read: 1, Write: 1}",
            "start {TypeUse: 1}",
            "current {Instantiate: 1}",
            "end {Call: 1}",
        ];
        assert_eq!(users("Form"), users_of_form);
        // But this has a member that is somewhere else.
        assert_eq!(users("current"), ["end {Read: 1}"]);
    }

    #[test]
    fn implementations_know_who_may_end_up_in_them() {
        let stores = "
            namespace Stores {
                interface IStore { void Load(); int Size { get; } }
                class Base { virtual void Stop() {} void Start() {} }
                class Disk : Base, IStore { void Load() {} int Size => 1; override void Stop() {} }
                class Fast : Disk { override void Stop(Base next) { next.Stop(); } }
                class Mock : IStore { void Load() {} int Size => 2; }
            }
            namespace Front {
                class Shop {
                    void Open(IStore store) { store.Load(); store.Load(); return store.Size; }
                    void Close(Base all) { all.Stop(); all.Start(); }
                }
            }";
        let files = [("Shop.csproj", "<Project />"), ("Shop.cs", stores)];
        let project = Project::new("implementations", &[LangId::CSharp], &files);
        let map = project.search(&project.open());
        let member = |around, name| {
            let around = block(&map, around);
            let mut inside = map.graph.children(around).iter().copied();
            inside.find(|&id| map.graph.node(id).name == name).unwrap()
        };
        let list = |relations: &[Relation]| {
            let name = |id: &NodeId| map.graph.node(*id).name.to_string();
            let line = |it: &Relation| {
                let ends: Vec<String> = it.ends.iter().map(name).collect();
                format!("{} {:?}: {}", name(&it.other), it.kinds, ends.join(" "))
            };
            relations.iter().map(line).collect::<Vec<_>>()
        };

        let load = map.relations(member("Disk", "Load"));
        assert_eq!(load.used_by, []);
        assert_eq!(list(&load.through), ["Open {Call: 2}: Load"]);
        assert_eq!(list(&load.uses), ["Load {Implements: 1}: Load"]);
        // What stands in for something that stands in for something.
        let stop = map.relations(member("Fast", "Stop"));
        assert_eq!(list(&stop.through), ["Close {Call: 1}: Stop"]);
        // That it calls the first of them is another matter. It only overrides the second.
        let uses = ["Stop {Override: 1}: Stop", "Base {TypeUse: 1}: Stop", "Stop {Call: 1}: Stop"];
        assert_eq!(list(&stop.uses), uses);
        // Nobody starts a `Disk` but the `Base` in it, and that has a block of its own.
        let disk = map.relations(block(&map, "Disk"));
        let through =
            ["Open {Call: 2, Read: 1}: Load Size", "Stop {Call: 1}: Stop", "Close {Call: 1}: Stop"];
        assert_eq!(list(&disk.through), through);
        // With the base types in it as well, everyone is an ordinary user.
        let all = map.relations(block(&map, "Stores"));
        assert_eq!((all.used_by.len(), all.through.len()), (2, 0));
        // For the interface itself, these are just users.
        let store = map.relations(block(&map, "IStore"));
        assert_eq!(store.through, []);
        let users = ["Open {Call: 2, TypeUse: 1, Read: 1}: Load IStore Size"];
        assert_eq!(list(&store.used_by), users);
        let names = store.behind.iter().map(|it| map.graph.node(it.other).name.as_str());
        let names: Vec<&str> = names.collect();
        assert_eq!(names, ["Disk", "Mock"], "and not each of their members again");
        let uses = disk.uses.iter().map(|it| map.graph.node(it.other).name.as_str());
        assert_eq!(uses.collect::<Vec<_>>(), ["Base", "IStore"]);
        assert_eq!(project.open().relations(member("Disk", "Load")), load, "it is saved as well");

        // The name of a member is not something that has to lead somewhere.
        project.write("Shop.cs", "class Order { void Add() {} int Total; }");
        let map = project.search(&project.open());
        assert_eq!((map.health().references, map.health().resolved), (0, 0));
    }

    #[test]
    fn functions_in_objects_can_implement_something() {
        let files = [
            SHOP[0],
            ("types.ts", "export interface Action { name: string; run(): void }"),
            ("save.ts", "export const save = { name: 'save', run() { function run() {} } };"),
            ("main.ts", "function all(actions) { actions.map((action) => action.run()); }"),
            // This is another implementation, and has nothing to do with the first one.
            ("undo.ts", "const step = 1;\nfunction undo() { return { run: step }; }"),
        ];
        let project = Project::new("objects", TS, &files);
        let map = project.search(&project.open());
        let save = related(&map, block(&map, "save"));
        assert_eq!(save[1], ["run x1: run", "name x1: save"]);
        let through = map.relations(block(&map, "save")).through;
        assert_eq!(through.len(), 1);
        assert_eq!(map.graph.node(through[0].other).name, "all");
    }

    /// Its syntax does not tell these apart.
    #[test]
    fn csharp_references_are_named_after_what_they_lead_to() {
        let shop = "
            interface Priced {}
            interface Taxed : Priced {}
            class IBase {}
            enum State { Open }
            class Order : IBase, Priced {
                bool Check(State s) { switch (s) { case State.Open: return s is State.Open; } }
            }
            [Table(Label = 1)] class Row {}
            class Rows { int First() { return Get(Row).Label; } }";
        let files = [("Shop.csproj", "<Project />"), ("Shop.cs", shop)];
        let project = Project::new("labels", &[LangId::CSharp], &files);
        let map = project.search(&project.open());
        let kinds = |name| {
            let Relations { used_by, behind, .. } = map.relations(block(&map, name));
            let kinds = |relation: &Relation| {
                format!("{} {:?}", map.graph.node(relation.other).name, relation.kinds)
            };
            behind.iter().chain(&used_by).map(kinds).collect::<Vec<_>>()
        };
        assert_eq!(kinds("Priced"), ["Order {Implements: 1}", "Taxed {Extends: 1}"]);
        assert_eq!(kinds("IBase"), ["Order {Extends: 1}"]);
        assert_eq!(kinds("Open"), ["Check {Read: 2}"]);
        // The type itself, and something in there that is no block.
        assert_eq!(kinds("Row"), ["First {TypeUse: 1, Read: 1}"]);
    }

    /// On the map, there is only one wire between two groups.
    #[test]
    fn a_group_knows_the_blocks_behind_its_wires() {
        let project =
            Project::new("behind", TS, &[("all.ts", &alphabets(&["draw", "get", "set"]))]);
        let map = project.search(&project.open());
        let [users, used] = related(&map, block(&map, "get… functions"));
        let expected = |format: fn(char) -> String| ('A'..='Z').map(format).collect::<Vec<_>>();
        assert_eq!(users, expected(|letter| format!("draw{letter} x1: get{letter}")));
        assert_eq!(used, expected(|letter| format!("set{letter} x1: get{letter}")));
        assert_eq!(found(&map, "functions"), Vec::<String>::new(), "a group is not in the code");
    }
}
