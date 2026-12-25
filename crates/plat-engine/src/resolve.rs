use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::future::join_all;
use futures_util::{StreamExt as _, stream};
use plat_langs::{VueMapper, may_lead_inside};
use plat_lsp::{
    Answer, Batch, Change, Failure, Joined, Limits, Location, Place, RelPath, Server, ServerSpec,
    StartError, join,
};
use plat_model::{LangId, LineCol, NodeKind, RefKind};
use plat_syntax::{Site, SourceFile};

use crate::Folder;

/// Files to look up at the same time. The client limits the requests they add up to.
const FILES_AT_ONCE: usize = 32;

/// A language server to ask about the files in one language.
#[derive(Clone, Debug)]
pub struct LanguageServer {
    pub lang: LangId,
    pub spec: ServerSpec,
    /// For TypeScript with Vue components.
    pub mapper: Option<VueMapper>,
}

/// What the servers said about every reference.
#[derive(Default)]
pub struct Answers {
    /// In the order of the sites in the facts of each file. `None` for names that nothing in the
    /// folder has. Those lead outside for certain, so nobody was asked.
    by_file: BTreeMap<RelPath, Vec<Option<Answer>>>,
    /// What servers say is wrong, such as a dependency they cannot find.
    pub problems: Vec<(LangId, Vec<String>)>,
    /// Servers that could not be asked at all.
    pub failures: Vec<(LangId, ResolveError)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Progress {
    /// The server for a language has loaded the folder.
    Ready(LangId),
    /// References looked up so far, in all languages.
    Resolved { done: usize, of: usize },
}

#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    #[error(transparent)]
    Start(#[from] StartError),
    #[error(transparent)]
    Failed(#[from] Failure),
    #[error("without a project file (.csproj), nothing says how the files belong together")]
    NoProject,
}

/// Asks language servers where every reference leads, all at the same time.
///
/// If one of them fails, the others go on. The servers may run code from the folder, so the user
/// must have agreed to that.
pub async fn resolve(
    folder: &Folder,
    servers: &[LanguageServer],
    progress: impl Fn(Progress) + Sync,
) -> Answers {
    let asked =
        |source: &&SourceFile| servers.iter().any(|server| server.lang == source.grammar.lang());
    let of = folder.sources.values().filter(asked).map(|source| source.facts.sites.len()).sum();
    let done = AtomicUsize::new(0);
    let advance = |count| {
        let done = done.fetch_add(count, Ordering::Relaxed) + count;
        progress(Progress::Resolved { done, of });
    };
    let searches: Vec<_> =
        servers.iter().map(|server| ask(folder, server, &progress, &advance)).collect();

    let mut answers = Answers::default();
    for (server, result) in servers.iter().zip(join_all(searches).await) {
        match result {
            Ok((by_file, problems)) => {
                answers.by_file.extend(by_file);
                answers.problems.push((server.lang, problems));
            }
            Err(error) => answers.failures.push((server.lang, error)),
        }
    }
    answers
}

type OfOne = (BTreeMap<RelPath, Vec<Option<Answer>>>, Vec<String>);

/// Asks one server about all files in its language.
async fn ask(
    folder: &Folder,
    server: &LanguageServer,
    progress: &(impl Fn(Progress) + Sync),
    advance: &(impl Fn(usize) + Sync),
) -> Result<OfOne, ResolveError> {
    let LanguageServer { lang, spec, mapper } = server;
    if *lang == LangId::CSharp && folder.projects.is_empty() {
        return Err(ResolveError::NoProject);
    }
    let mut spec = spec.clone();
    if let Some(mapper) = mapper {
        mapper.add_to(&mut spec);
    }
    let server = Server::start(&spec, folder.workspace.clone(), Limits::default()).await?;
    let client = server.client();
    if let Some(mapper) = mapper {
        // Before the components, so that the server knows what to do with them.
        let configure = |(file, text): (&RelPath, &String)| {
            let text = mapper.configure(text)?;
            Some(Change::Text { file: file.clone(), language: "jsonc", text })
        };
        let configs: Vec<Change> = folder.configs.iter().filter_map(configure).collect();
        client.sync(configs).await;
    }
    let sources = folder.sources.iter().filter(|(_, source)| source.grammar.lang() == *lang);
    let sources: BTreeMap<&RelPath, &SourceFile> = sources.collect();
    let texts: Vec<_> =
        sources.iter().map(|(file, source)| (*file, source.text.as_str())).collect();
    let projects: Vec<&RelPath> = folder.projects.keys().collect();
    plat_langs::introduce(client, *lang, &texts, &projects).await?;
    client.ready().await?;
    progress(Progress::Ready(*lang));

    let names = names(sources.values().copied());
    let question = |(file, source): (&RelPath, &SourceFile)| {
        let position = |site: &Site| {
            may_lead_inside(*lang, site.kind, site.span.of(&source.text), &names)
                .then(|| source.lines.utf16(&source.text, site.span.start))
        };
        let asked: Vec<Option<LineCol>> = source.facts.sites.iter().map(position).collect();
        let positions = asked.iter().flatten().copied().collect();
        (Batch { file: file.clone(), content: source.content, positions }, asked)
    };
    let questions: Vec<_> = sources.into_iter().map(question).collect();
    let mut answers = stream::iter(questions)
        .map(async |(batch, asked)| (client.definitions(&batch).await, batch.file, asked))
        .buffer_unordered(FILES_AT_ONCE);
    let mut by_file = BTreeMap::new();
    while let Some((answers, file, asked)) = answers.next().await {
        let mut answers = answers.expect("nobody changes a file while this runs").into_iter();
        advance(asked.len());
        by_file
            .insert(file, asked.iter().map(|asked| asked.and_then(|_| answers.next())).collect());
    }
    drop(answers);
    let problems = client.status().borrow().problems.clone();
    server.stop().await;
    Ok((by_file, problems))
}

/// Whether a reference should make no wire, because it leads to something without a block of its own:
/// a variable, a parameter, or a property somewhere inside of a declaration.
///
/// Usually, the declaration around that can stand for it. But not if the reference comes from in
/// there too, and not for the options that a call passes to a function.
fn is_inner(
    location: &Location,
    file: &RelPath,
    site: usize,
    sources: &HashMap<RelPath, SourceFile>,
) -> bool {
    let Place::Inside(target) = &location.place else { return false };
    let (from, Some(to)) = (&sources[file], sources.get(target)) else { return false };
    let site = &from.facts.sites[site];
    let start = to.lines.offset_of_utf16(&to.text, location.start);
    let decl = to.facts.enclosing(start);
    let is_name = |decl: u32| to.facts.decls[decl as usize].name_span.start == start;
    // For `run = () => {}`, TypeScript leads to the function on the right. That is a declaration too.
    let has_same_name = to.text[start as usize..].starts_with(site.span.of(&from.text));
    if decl.is_some_and(is_name) || !has_same_name {
        return false;
    }
    let is_function =
        |decl: u32| matches!(to.facts.decls[decl as usize].kind, NodeKind::Callable(_));
    target == file && to.facts.is_around(decl, site.owner)
        || site.kind == RefKind::Write && decl.is_some_and(is_function)
}

/// Every name that is declared in these files.
fn names<'a>(sources: impl Iterator<Item = &'a SourceFile>) -> HashSet<&'a str> {
    let mut names = HashSet::new();
    for SourceFile { facts, text, .. } in sources {
        names.extend(facts.decls.iter().map(|decl| decl.name.as_str()));
        names.extend(facts.aliases.iter().map(|alias| alias.name.of(text)));
    }
    names
}

impl Answers {
    /// What a server would say about some languages if names were all that counts: each one leads to
    /// everything that is called like that. If nothing is, it leads to where an object gets it.
    #[cfg(test)]
    pub(crate) fn by_name(folder: &Folder, langs: &[LangId]) -> Answers {
        let sources = || {
            let sources = folder.sources.iter();
            sources.filter(|(_, source)| langs.contains(&source.grammar.lang()))
        };
        let mut places: BTreeMap<&str, Vec<Location>> = BTreeMap::new();
        for (file, source) in sources() {
            for decl in &source.facts.decls {
                let at = |offset| source.lines.utf16(&source.text, offset);
                places.entry(&decl.name).or_default().push(Location {
                    place: Place::Inside(file.clone()),
                    start: at(decl.name_span.start),
                    end: at(decl.name_span.end),
                });
            }
        }
        for (file, source) in sources() {
            for site in source.facts.sites.iter().filter(|site| site.kind == RefKind::Write) {
                let at = |offset| source.lines.utf16(&source.text, offset);
                places.entry(site.span.of(&source.text)).or_insert_with(|| {
                    let place = Place::Inside(file.clone());
                    vec![Location { place, start: at(site.span.start), end: at(site.span.end) }]
                });
            }
        }
        let answers = sources().map(|(file, source)| {
            let answer = |site: &Site| match places.get(site.span.of(&source.text)) {
                Some(places) => Some(Answer::Found(places.clone())),
                None => Some(Answer::NotFound),
            };
            (file.clone(), source.facts.sites.iter().map(answer).collect())
        });
        Answers {
            by_file: answers.collect(),
            problems: langs.iter().map(|&lang| (lang, vec![])).collect(),
            failures: vec![],
        }
    }

    /// Where a reference leads, by its position among the sites of its file.
    ///
    /// Usually to one place. To none if the server knows nothing or failed.
    pub fn targets(
        &self,
        file: &RelPath,
        site: usize,
        sources: &HashMap<RelPath, SourceFile>,
    ) -> Vec<Joined> {
        self.targets_where(file, site, sources, |_, _, _| true)
    }

    /// The same without what makes no wire, see [`is_inner`].
    pub(crate) fn wired_targets(
        &self,
        file: &RelPath,
        site: usize,
        sources: &HashMap<RelPath, SourceFile>,
    ) -> Vec<Joined> {
        self.targets_where(file, site, sources, |location, file, site| {
            !is_inner(location, file, site, sources)
        })
    }

    /// `is_wanted` has a say about each location that is not an alias, given the reference that
    /// leads there.
    fn targets_where(
        &self,
        file: &RelPath,
        site: usize,
        sources: &HashMap<RelPath, SourceFile>,
        is_wanted: impl Fn(&Location, &RelPath, usize) -> bool,
    ) -> Vec<Joined> {
        let targets = |file: &RelPath, site: usize| -> Vec<Joined> {
            let answer = self.by_file.get(file).and_then(|answers| answers[site].as_ref());
            let locations = match answer {
                Some(Answer::Found(locations)) => locations.as_slice(),
                Some(Answer::NotFound | Answer::Failed(_)) | None => &[],
            };
            let target = |location| match join(location, sources) {
                alias @ Joined::Alias(..) => Some(alias),
                target => is_wanted(location, file, site).then_some(target),
            };
            locations.iter().filter_map(target).collect()
        };
        // In TypeScript, an alias in another file is something that this file offers. It may have
        // that from a library, but whoever uses it depends on the file.
        let is_followed =
            |home: &RelPath| home == file || sources[home].grammar.lang() != LangId::TypeScript;
        let follow = |target| match target {
            Joined::Alias(home, site) if is_followed(&home) => {
                let mut targets = targets(&home, site as usize);
                // An import that leads to itself is one of something that the server cannot find.
                targets.retain(|it| !matches!(it, Joined::Alias(again, _) if *again == home));
                targets
            }
            target => vec![target],
        };
        targets(file, site).into_iter().flat_map(follow).collect()
    }

    /// The answers about each file, in the order of its sites. `None` where nobody was asked,
    /// because nothing in the folder has that name.
    pub fn by_file(&self) -> impl Iterator<Item = (&RelPath, &[Option<Answer>])> {
        self.by_file.iter().map(|(file, answers)| (file, answers.as_slice()))
    }
}

#[cfg(test)]
mod tests {
    use plat_syntax::Grammar;

    use super::*;

    /// Some files, and what a server says about them.
    struct Code {
        sources: HashMap<RelPath, SourceFile>,
        answers: Answers,
    }

    /// A name in a file, with a bar before it to tell it from others: `return |size`.
    type At<'a> = (&'a str, &'a str);

    impl Code {
        fn new(files: &[(&str, &str)]) -> Code {
            let parse = |&(file, text): &(&str, &str)| {
                let grammar = Grammar::for_path(file).expect("a file that we read");
                (RelPath::new(file), SourceFile::parse(grammar, text.to_owned()))
            };
            let sources: HashMap<RelPath, SourceFile> = files.iter().map(parse).collect();
            let nothing = |(file, source): (&RelPath, &SourceFile)| {
                (file.clone(), vec![None; source.facts.sites.len()])
            };
            let by_file = sources.iter().map(nothing).collect();
            Code { answers: Answers { by_file, ..Answers::default() }, sources }
        }

        fn offset(&self, (file, name): At) -> u32 {
            let text = &self.sources[file].text;
            let start = text.find(&name.replace('|', "")).expect("it is in the file");
            (start + name.find('|').expect("a mark")) as u32
        }

        fn site(&self, at: At) -> usize {
            let offset = self.offset(at);
            let sites = &self.sources[at.0].facts.sites;
            sites.iter().position(|site| site.span.start == offset).expect("a reference")
        }

        fn answer(&mut self, from: At, to: At) {
            let SourceFile { lines, text, .. } = &self.sources[to.0];
            let start = lines.utf16(text, self.offset(to));
            let place = Place::Inside(RelPath::new(to.0));
            let answer = Answer::Found(vec![Location { place, start, end: start }]);
            let site = self.site(from);
            self.answers.by_file.get_mut(from.0).expect("a file")[site] = Some(answer);
        }

        fn wired(&self, from: At) -> Vec<String> {
            let file = RelPath::new(from.0);
            let targets = self.answers.wired_targets(&file, self.site(from), &self.sources);
            let describe = |target| match target {
                Joined::Decl(file, decl) => {
                    let path = self.sources[&file].facts.local_path(decl);
                    path.iter().fold(format!("{file} "), |path, part| path + &part.to_string())
                }
                Joined::File(file) | Joined::Alias(file, _) => file.to_string(),
                Joined::Outside(uri) => uri.to_string(),
            };
            targets.into_iter().map(describe).collect()
        }
    }

    #[test]
    fn an_import_stands_for_what_is_imported() {
        let mut code = Code::new(&[
            ("save.ts", "export function save() {}"),
            ("main.ts", "import { save as store } from './save';\nconst all = { store };"),
            ("name.ts", "import clsx from 'clsx';\nconst all = clsx('a');"),
        ]);
        code.answer(("main.ts", "{ |store }"), ("main.ts", "as |store"));
        code.answer(("main.ts", "{ |save as"), ("save.ts", "|save"));
        assert_eq!(code.wired(("main.ts", "{ |store }")), ["save.ts save()."]);
        // This is what the server does if the library is not installed.
        code.answer(("name.ts", "|clsx("), ("name.ts", "import |clsx"));
        code.answer(("name.ts", "import |clsx"), ("name.ts", "import |clsx"));
        assert_eq!(code.wired(("name.ts", "|clsx(")), [""; 0]);
        assert_eq!(code.wired(("name.ts", "import |clsx")), [""; 0]);
    }

    #[test]
    fn a_csharp_alias_can_hold_for_all_files() {
        let mut code = Code::new(&[
            ("Usings.cs", "global using Rule = Shop.IPriceRule;"),
            ("Pricing.cs", "namespace Shop;\ninterface IPriceRule {}"),
            ("Order.cs", "class Order { Rule rule; }"),
        ]);
        code.answer(("Order.cs", "|Rule"), ("Usings.cs", "|Rule"));
        code.answer(("Usings.cs", ".|IPriceRule"), ("Pricing.cs", "|IPriceRule"));
        assert_eq!(code.wired(("Order.cs", "|Rule")), ["Pricing.cs Shop/IPriceRule#"]);
    }

    #[test]
    fn a_module_variable_without_a_block_stands_for_the_property_in_it() {
        let mut code = Code::new(&[
            ("rows.ts", "export function useRows() { return { rows: [1] }; }"),
            (
                "table.ts",
                "export const { rows: all = [] } = useRows();\nconst first = () => all[0];",
            ),
            ("main.ts", "import { all } from './table';"),
        ]);
        code.answer(("table.ts", "{ |rows"), ("rows.ts", "{ |rows"));
        code.answer(("table.ts", "=> |all"), ("table.ts", "rows: |all"));
        assert_eq!(code.wired(("table.ts", "=> |all")), ["rows.ts useRows()."]);
        // Others get it from this file, wherever that has it from.
        code.answer(("main.ts", "|all"), ("table.ts", "rows: |all"));
        assert_eq!(code.wired(("main.ts", "|all")), ["table.ts"]);
    }

    #[test]
    fn code_does_not_use_what_is_around_it_by_using_a_name_in_there() {
        let mut code = Code::new(&[
            (
                "box.ts",
                "export class Box<T> {\n  item: T;\n  copy = () => new Box(this.item);\n}\n\
                 const walk = () => {\n  function step() { walk(); }\n};\n\
                 export function open(o: { path: string }) {}",
            ),
            ("main.ts", "import { open } from './box';\nconst file = open({ path: '' }).path;"),
        ]);
        code.answer(("box.ts", "item: |T"), ("box.ts", "Box<|T"));
        assert_eq!(code.wired(("box.ts", "item: |T")), [""; 0]);
        code.answer(("box.ts", "new |Box"), ("box.ts", "class |Box"));
        assert_eq!(code.wired(("box.ts", "new |Box")), ["box.ts Box#"]);
        // The server leads to the function here, and not to its name.
        code.answer(("box.ts", "{ |walk"), ("box.ts", "walk = |() =>"));
        assert_eq!(code.wired(("box.ts", "{ |walk")), ["box.ts walk()."]);

        // The options of a call belong to it. What comes out of it is another matter.
        code.answer(("main.ts", "{ |path"), ("box.ts", "{ |path"));
        assert_eq!(code.wired(("main.ts", "{ |path")), [""; 0]);
        code.answer(("main.ts", ").|path"), ("box.ts", "{ |path"));
        assert_eq!(code.wired(("main.ts", ").|path")), ["box.ts open()."]);
    }
}
