use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::future::join_all;
use futures_util::{StreamExt as _, stream};
use plat_langs::{Tour, VueMapper, is_tsconfig, may_lead_inside};
use plat_lsp::{
    Answer, Batch, Change, Failure, Joined, Limits, Location, Place, RelPath, Server, ServerSpec,
    StartError, join,
};
use plat_model::{LangId, LineCol, NodeKind, RefKind};
use plat_syntax::{Site, SourceFile};

use crate::Folder;
use crate::heritage::{Heritage, type_around};
use crate::leads::Leads;
use crate::overrides::overrides;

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
    /// folder has. Those lead outside for certain, so nobody was asked. Also for members that
    /// implement or override nothing.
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
    let sites = folder.sources.values().filter(asked).map(|source| source.facts.sites.len());
    let bases: Vec<Bases> = servers.iter().map(|server| bases(folder, server.lang)).collect();
    let of =
        sites.sum::<usize>() + bases.iter().flatten().map(|(_, sites)| sites.len()).sum::<usize>();
    let done = AtomicUsize::new(0);
    let advance = |count| {
        let done = done.fetch_add(count, Ordering::Relaxed) + count;
        progress(Progress::Resolved { done, of });
    };
    let searches = servers.iter().zip(bases);
    let searches: Vec<_> =
        searches.map(|(server, bases)| ask(folder, server, bases, &progress, &advance)).collect();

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
    for ((file, site), answer) in overrides(&answers, &folder.sources) {
        if let Some(answers) = answers.by_file.get_mut(&file) {
            answers[site] = Some(answer);
        }
    }
    answers
}

type OfOne = (BTreeMap<RelPath, Vec<Option<Answer>>>, Vec<String>);

/// Members of types that may be implemented or overridden, by the position of their site in the
/// facts of each file.
type Bases<'a> = Vec<(&'a RelPath, Vec<usize>)>;

/// Which of them to ask a server about. None for TypeScript, see [`overrides`].
fn bases(folder: &Folder, lang: LangId) -> Bases<'_> {
    if lang == LangId::TypeScript {
        return vec![];
    }
    let sources = || folder.sources.iter().filter(|(_, source)| source.grammar.lang() == lang);
    let overridable = Heritage::new(sources().map(|(_, source)| source)).overridable();
    let in_file = |(file, source): (_, &SourceFile)| {
        let decls = &source.facts.decls;
        let is_asked = |site: &Site| {
            let member = site.owner.filter(|_| site.kind == RefKind::Override);
            let member = member.map(|member| &decls[member as usize]);
            let around = member.and_then(|member| type_around(&source.facts, member));
            around.zip(member).is_some_and(|(around, member)| {
                overridable.contains(&(around.name.as_str(), member.name.as_str()))
            })
        };
        let sites = source.facts.sites.iter().enumerate().filter(|(_, site)| is_asked(site));
        (file, sites.map(|(index, _)| index).collect())
    };
    sources().map(in_file).filter(|(_, sites): &(_, Vec<usize>)| !sites.is_empty()).collect()
}

/// Asks one server about all files in its language.
async fn ask(
    folder: &Folder,
    server: &LanguageServer,
    bases: Bases<'_>,
    progress: &(impl Fn(Progress) + Sync),
    advance: &(impl Fn(usize) + Sync),
) -> Result<OfOne, ResolveError> {
    let leads = (server.lang == LangId::TypeScript).then(|| Leads::new(folder));
    let Some(leads) = leads.filter(|leads| !leads.is_empty()) else {
        return search(folder, server, bases, None, progress, advance).await;
    };
    // The server was not made for configs that are not on the disk, and has crashed on some. If it
    // does, we do without them.
    let counted = AtomicUsize::new(0);
    let count = |more| {
        counted.fetch_add(more, Ordering::Relaxed);
        advance(more);
    };
    let is_gone = |answer: &Option<Answer>| matches!(answer, Some(Answer::Failed(Failure::Gone)));
    match search(folder, server, bases.clone(), Some(&leads), progress, &count).await {
        Err(ResolveError::Failed(Failure::Gone)) => {}
        Ok((by_file, _)) if by_file.values().flatten().any(is_gone) => {}
        result => return result,
    }
    let count_new = |more: usize| {
        let less = |counted: usize| Some(counted.saturating_sub(more));
        let before = counted.try_update(Ordering::Relaxed, Ordering::Relaxed, less);
        advance(more.saturating_sub(before.unwrap_or_default()));
    };
    search(folder, server, bases, None, progress, &count_new).await
}

async fn search(
    folder: &Folder,
    server: &LanguageServer,
    bases: Bases<'_>,
    leads: Option<&Leads<'_>>,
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
    // Before the code, so that the server knows what to do with it.
    let mut configs = leads.map(|leads| leads.for_all(folder)).unwrap_or_default();
    if let Some(mapper) = mapper {
        for (file, text) in &folder.configs {
            configs.entry(file.clone()).or_insert_with(|| text.clone());
        }
        for (_, text) in configs.iter_mut().filter(|(file, _)| is_tsconfig(file.as_str())) {
            if let Some(configured) = mapper.configure(text) {
                *text = configured;
            }
        }
    }
    client.sync(in_order(folder, configs)).await;
    let sources = || folder.sources.iter().filter(|(_, source)| source.grammar.lang() == *lang);
    let texts = sources().map(|(file, source)| (file, source.text.as_str())).collect();
    let projects: Vec<&RelPath> = folder.projects.keys().collect();
    let mut tour = Tour::new(client, *lang, texts, folder.configs.keys(), &projects).await;

    let names = names(sources().map(|(_, source)| source));
    let question = |file: &RelPath| {
        let source = &folder.sources[file];
        let is_asked = |site: &Site| match (site.kind, site.owner) {
            // The server knows what type the object has to be. For the members of a type, it only
            // knows the other direction, see below.
            (RefKind::Override, Some(member)) => {
                type_around(&source.facts, &source.facts.decls[member as usize]).is_none()
            }
            (kind, _) => may_lead_inside(*lang, kind, site.span.of(&source.text), &names),
        };
        let position =
            |site: &Site| is_asked(site).then(|| source.lines.utf16(&source.text, site.span.start));
        let asked: Vec<Option<LineCol>> = source.facts.sites.iter().map(position).collect();
        let positions = asked.iter().flatten().copied().collect();
        (Batch { file: file.clone(), content: source.content, positions }, asked)
    };
    let mut by_file: BTreeMap<RelPath, Vec<Option<Answer>>> = BTreeMap::new();
    let mut is_ready = false;
    loop {
        if let Some(leads) = leads {
            client.sync(in_order(folder, leads.for_strays(tour.strays()))).await;
        }
        let Some(files) = tour.next().await? else { break };
        if !is_ready {
            client.ready().await?;
            progress(Progress::Ready(*lang));
            is_ready = true;
        }
        let questions: Vec<_> = files.into_iter().map(question).collect();
        let mut answers = stream::iter(questions)
            .map(async |(batch, asked)| (client.definitions(&batch).await, batch.file, asked))
            .buffer_unordered(FILES_AT_ONCE);
        while let Some((answers, file, asked)) = answers.next().await {
            let mut answers = answers.expect("nobody changes a file while this runs").into_iter();
            advance(asked.len());
            let answers = asked.iter().map(|asked| asked.and_then(|_| answers.next())).collect();
            by_file.insert(file, answers);
        }
    }

    let question = |(file, sites): (&RelPath, Vec<usize>)| {
        let source = &folder.sources[file];
        let start = |&site: &usize| source.facts.sites[site].span.start;
        let positions = sites.iter().map(|site| source.lines.utf16(&source.text, start(site)));
        (
            Batch { file: file.clone(), content: source.content, positions: positions.collect() },
            sites,
        )
    };
    let questions: Vec<_> = bases.into_iter().map(question).collect();
    let mut answers = stream::iter(questions)
        .map(async |(batch, sites)| (client.implementations(&batch).await, batch, sites))
        .buffer_unordered(FILES_AT_ONCE);
    while let Some((answers, batch, sites)) = answers.next().await {
        let answers = answers.expect("nobody changes a file while this runs");
        advance(sites.len());
        for ((answer, site), at) in answers.into_iter().zip(sites).zip(batch.positions) {
            lead_back(&mut by_file, &folder.sources, (&batch.file, site), at, answer);
        }
    }
    drop(answers);
    let problems = client.status().borrow().problems.clone();
    server.stop().await;
    Ok((by_file, problems))
}

/// How to show config files to TypeScript's server that are different from those on the disk, or not
/// there at all.
fn in_order(folder: &Folder, configs: BTreeMap<RelPath, String>) -> Vec<Change> {
    let show = |file: &RelPath, text| Change::Text { file: file.clone(), language: "jsonc", text };
    let (mut real, made_up): (Vec<_>, Vec<_>) =
        configs.into_iter().partition(|(file, _)| folder.configs.contains_key(file));
    // The server loads the whole project of a `tsconfig.json` as soon as it is opened. We will come
    // to each one later, so they are empty at first. The outer ones go first, because it looks at
    // them as well.
    real.sort_by_key(|(file, _)| file.as_str().matches('/').count());
    let empty = real.iter().map(|(file, _)| show(file, r#"{ "files": [] }"#.to_owned()));
    let empty: Vec<Change> = empty.collect();
    // It only finds what we made up if that is there before the first one that refers to it.
    let texts = made_up.into_iter().chain(real).map(|(file, text)| show(&file, text));
    empty.into_iter().chain(texts).collect()
}

/// Turns the answer around. A server tells what implements a member, given by its file and the
/// position of its site there. We want to know for each of those what it implements.
fn lead_back(
    by_file: &mut BTreeMap<RelPath, Vec<Option<Answer>>>,
    sources: &HashMap<RelPath, SourceFile>,
    base: (&RelPath, usize),
    at: LineCol,
    answer: Answer,
) {
    let mut answer_for = |(file, site): (&RelPath, usize), given: Answer| {
        // There are none for files that belong to another server.
        let Some(answers) = by_file.get_mut(file) else { return };
        match (&mut answers[site], given) {
            (Some(Answer::Found(known)), Answer::Found(more)) => known.extend(more),
            (Some(Answer::Found(_)), _) => {}
            (answer, given) => *answer = Some(given),
        }
    };
    match answer {
        Answer::Found(members) => {
            let place = Place::Inside(base.0.clone());
            let there = Answer::Found(vec![Location { place, start: at, end: at }]);
            let members = members.iter().filter_map(|member| override_at(member, sources));
            // The server can count the member itself among them.
            for member in members.filter(|&member| member != base) {
                answer_for(member, there.clone());
            }
        }
        Answer::NotFound => {}
        failed @ Answer::Failed(_) => answer_for(base, failed),
    }
}

/// The member whose name is at a location, by its file and the position of its site there.
fn override_at<'a>(
    location: &Location,
    sources: &'a HashMap<RelPath, SourceFile>,
) -> Option<(&'a RelPath, usize)> {
    let Place::Inside(file) = &location.place else { return None };
    let (file, SourceFile { facts, lines, text, .. }) = sources.get_key_value(file)?;
    let start = lines.offset_of_utf16(text, location.start);
    let first = facts.sites.partition_point(|site| site.span.start < start);
    let here = facts.sites[first..].iter().take_while(|site| site.span.start == start);
    let here = here.enumerate().find(|(_, site)| site.kind == RefKind::Override);
    here.map(|(index, _)| (file, first + index))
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
    if site.kind == RefKind::Override {
        return !decl.is_some_and(is_name);
    }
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
    /// everything that is called like that, except to members that implement or override another
    /// one. If nothing is, it leads to where an object gets it.
    #[cfg(test)]
    pub(crate) fn by_name(folder: &Folder, langs: &[LangId]) -> Answers {
        use plat_model::Span;
        use plat_syntax::Decl;

        use crate::heritage::is_abstract;

        let sources = || {
            let sources = folder.sources.iter();
            sources.filter(|(_, source)| langs.contains(&source.grammar.lang()))
        };
        let place = |file: &RelPath, source: &SourceFile, span: Span| {
            let [start, end] =
                [span.start, span.end].map(|at| source.lines.utf16(&source.text, at));
            Location { place: Place::Inside(file.clone()), start, end }
        };
        // With the type around it.
        let mut places: BTreeMap<&str, Vec<(Option<&Decl>, Location)>> = BTreeMap::new();
        for (file, source) in sources() {
            for decl in &source.facts.decls {
                let around = type_around(&source.facts, decl);
                let place = place(file, source, decl.name_span);
                places.entry(&decl.name).or_default().push((around, place));
            }
        }
        for (file, source) in sources() {
            for site in source.facts.sites.iter().filter(|site| site.kind == RefKind::Write) {
                let places = places.entry(site.span.of(&source.text));
                places.or_insert_with(|| vec![(None, place(file, source, site.span))]);
            }
        }
        let heritage = Heritage::new(sources().map(|(_, source)| source));
        let answers = sources().map(|(file, SourceFile { facts, text, .. })| {
            let answer = |site: &Site| {
                let owner = site.owner.map(|owner| &facts.decls[owner as usize]);
                let around = owner.and_then(|owner| type_around(facts, owner));
                let bases = around.map(|around| heritage.bases(&around.name));
                let places = places.get(site.span.of(text)).into_iter().flatten();
                let is_one_of = |bases: &HashSet<&str>| {
                    let mut types = places.clone().filter_map(|(around, _)| *around);
                    types.any(|around| bases.contains(around.name.as_str()))
                };
                let is_meant = |around: Option<&Decl>| match (&bases, around) {
                    _ if site.kind != RefKind::Override => {
                        !around.is_some_and(|it| is_one_of(&heritage.bases(&it.name)))
                    }
                    (Some(bases), Some(around)) => bases.contains(around.name.as_str()),
                    // An object can be of any type that has no code of its own.
                    (None, Some(around)) => is_abstract(around),
                    (_, None) => false,
                };
                let places = places.clone().filter(|(around, _)| is_meant(*around));
                let places: Vec<Location> = places.map(|(_, place)| place.clone()).collect();
                match site.kind {
                    _ if !places.is_empty() => Some(Answer::Found(places)),
                    RefKind::Override => None,
                    _ => Some(Answer::NotFound),
                }
            };
            (file.clone(), facts.sites.iter().map(answer).collect())
        });
        Answers {
            by_file: answers.collect(),
            problems: langs.iter().map(|&lang| (lang, vec![])).collect(),
            failures: vec![],
        }
    }

    /// The same if the servers had found nothing.
    #[cfg(test)]
    pub(crate) fn forgotten(mut self) -> Answers {
        for answer in self.by_file.values_mut().flatten() {
            *answer = answer.as_ref().map(|_| Answer::NotFound);
        }
        self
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

    /// Whether a reference leads to the very place where it is. That is so for the `size` in
    /// `{ size: 1 }` if nobody knows what type the object has to be.
    pub(crate) fn leads_to_itself(&self, file: &RelPath, site: usize, source: &SourceFile) -> bool {
        let answer = self.by_file.get(file).and_then(|answers| answers[site].as_ref());
        let Some(Answer::Found(locations)) = answer else { return false };
        let start = source.lines.utf16(&source.text, source.facts.sites[site].span.start);
        let is_here = |location: &Location| {
            location.start == start
                && matches!(&location.place, Place::Inside(place) if place == file)
        };
        !locations.is_empty() && locations.iter().all(is_here)
    }

    /// Whether the server looked for something and has no idea where it is.
    ///
    /// If it cannot find what an import is about, it leads to the import. That says nothing.
    pub(crate) fn is_lost(
        &self,
        file: &RelPath,
        site: usize,
        sources: &HashMap<RelPath, SourceFile>,
    ) -> bool {
        let (Some(answers), Some(source)) = (self.by_file.get(file), sources.get(file)) else {
            return false;
        };
        let SourceFile { facts, lines, text, .. } = source;
        // The import in this file that a location is in.
        let import = |location: &Location| {
            let is_here = matches!(&location.place, Place::Inside(place) if place == file);
            let start = is_here.then(|| lines.offset_of_utf16(text, location.start))?;
            let alias = facts.aliases.iter().find(|alias| alias.name.contains(start));
            // `export { a } from './a'` makes no name that could be used here.
            let exported = || {
                let site = facts.sites.partition_point(|site| site.span.start < start);
                let is_it = |it: &&Site| it.kind == RefKind::Import && it.span.start == start;
                facts.sites.get(site).filter(is_it).map(|_| site)
            };
            alias.map(|alias| alias.site as usize).or_else(exported)
        };
        // From a name to its import, and from there to itself.
        let mut at = site;
        for _ in 0..2 {
            at = match &answers[at] {
                Some(Answer::NotFound) => return true,
                Some(Answer::Found(locations)) => {
                    let mut imports = locations.iter().map(import);
                    let Some(Some(first)) = imports.next() else { return false };
                    if !imports.all(|import| import == Some(first)) {
                        return false;
                    }
                    if first == at {
                        return true;
                    }
                    first
                }
                Some(Answer::Failed(_)) | None => return false,
            };
        }
        false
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

        let is_lost = |code: &Code, at: At| {
            code.answers.is_lost(&RelPath::new(at.0), code.site(at), &code.sources)
        };
        assert!(is_lost(&code, ("name.ts", "|clsx(")));
        assert!(is_lost(&code, ("name.ts", "import |clsx")));
        assert!(!is_lost(&code, ("main.ts", "{ |store }")));
        assert!(!is_lost(&code, ("main.ts", "{ |save as")));
    }

    #[test]
    fn what_a_file_only_passes_on_can_be_lost_too() {
        let mut code = Code::new(&[
            ("index.ts", "export { save } from 'store';\nexport { load } from './load';"),
            ("load.ts", "export function load() { return { size: 1 }; }"),
        ]);
        code.answer(("index.ts", "{ |save"), ("index.ts", "{ |save"));
        code.answer(("index.ts", "{ |load"), ("load.ts", "|load"));
        code.answer(("load.ts", "{ |size"), ("load.ts", "{ |size"));
        let ask = |ask: fn(&Answers, &RelPath, usize, &Code) -> bool, at: At| {
            ask(&code.answers, &RelPath::new(at.0), code.site(at), &code)
        };
        let is_lost = |answers: &Answers, file: &RelPath, site, code: &Code| {
            answers.is_lost(file, site, &code.sources)
        };
        assert!(ask(is_lost, ("index.ts", "{ |save")));
        assert!(!ask(is_lost, ("index.ts", "{ |load")));
        // A property without a type is where it is. There is nothing to be found elsewhere.
        assert!(!ask(is_lost, ("load.ts", "{ |size")));
        let leads_to_itself = |answers: &Answers, file: &RelPath, site, code: &Code| {
            answers.leads_to_itself(file, site, &code.sources[file])
        };
        assert!(ask(leads_to_itself, ("load.ts", "{ |size")));
        assert!(!ask(leads_to_itself, ("index.ts", "{ |load")));
    }

    #[test]
    fn answers_about_a_base_are_answers_about_its_members() {
        let mut code = Code::new(&[
            ("store.ts", "export interface Store { load(): void; size: number }"),
            (
                "disk.ts",
                "class Disk implements Store { load() {} size = 1; }\nconst all = { load };",
            ),
            ("deep.ts", "class Deep extends Disk { load() {} }"),
            ("Page.cs", "class Page { void load() {} }"),
        ]);
        // Another server was asked about that one.
        code.answers.by_file.remove("Page.cs");
        let mut say = |base: At, answer: Vec<At>| {
            let location = |&(file, name): &At| {
                let source = &code.sources[file];
                let start = source.lines.utf16(&source.text, code.offset((file, name)));
                Location { place: Place::Inside(RelPath::new(file)), start, end: start }
            };
            let at = location(&base).start;
            let answer = match answer[..] {
                [] => Answer::Failed(Failure::TimedOut),
                _ => Answer::Found(answer.iter().map(location).collect()),
            };
            let base = (&RelPath::new(base.0), code.site(base));
            lead_back(&mut code.answers.by_file, &code.sources, base, at, answer);
        };
        let (store, disk, deep) =
            (("store.ts", "|load"), ("disk.ts", "{ |load"), ("deep.ts", "|load"));
        // The last one only mentions something, and this is not what it mentions.
        let shorthand = ("disk.ts", "all = { |load");
        say(store, vec![store, disk, deep, shorthand, ("Page.cs", "|load")]);
        say(disk, vec![disk, deep]);
        say(deep, vec![]);
        say(("disk.ts", "|size"), vec![]);
        assert_eq!(code.wired(shorthand), [""; 0]);
        assert_eq!(code.wired(store), [""; 0]);
        assert_eq!(code.wired(disk), ["store.ts Store#load()."]);
        assert_eq!(code.wired(deep), ["store.ts Store#load().", "disk.ts Disk#load()."]);
        let failed = &code.answers.by_file["disk.ts"][code.site(("disk.ts", "|size"))];
        assert_eq!(*failed, Some(Answer::Failed(Failure::TimedOut)));
    }

    #[test]
    fn an_object_only_implements_what_has_a_block() {
        let mut code = Code::new(&[
            ("types.ts", "export interface Action { run(): void }"),
            ("open.ts", "export function open(o: { run: () => void }) {}"),
            ("main.ts", "const save = { run() {} };\nopen({ run: () => {} });"),
        ]);
        code.answer(("main.ts", "save = { |run"), ("types.ts", "|run"));
        assert_eq!(code.wired(("main.ts", "save = { |run")), ["types.ts Action#run()."]);
        code.answer(("main.ts", "open({ |run"), ("open.ts", "|run"));
        assert_eq!(code.wired(("main.ts", "open({ |run")), [""; 0]);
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

    /// What the members of all classes take the place of, as `file:line -> file:line`.
    fn overridden(code: &Code) -> Vec<String> {
        let mut found = Vec::new();
        for ((file, site), answer) in overrides(&code.answers, &code.sources) {
            let SourceFile { facts, lines, .. } = &code.sources[&file];
            let line = lines.utf8(facts.sites[site].span.start).line + 1;
            let Answer::Found(bases) = answer else { panic!("{answer:?}") };
            for Location { place, start, .. } in bases {
                let Place::Inside(base) = place else { panic!("{place:?}") };
                found.push(format!("{file}:{line} -> {base}:{}", start.line + 1));
            }
        }
        found
    }

    #[test]
    fn a_member_takes_the_place_of_those_in_the_types_that_its_class_names() {
        let types = "export interface Store {
            load(): void
            size: number }
            export interface Big extends Store {
            load(): void
            flush(): void }
            export class Base { constructor() {}
            stop() {}
            static make() {}
            private #lock() {}
            flush() {} }";
        let classes = "import { Base, Big } from './types'
            class Disk extends Base implements Big { constructor() { super() }
            load(fast: boolean): void
            load() {}
            size = 1
            make() {}
            #lock() {} }
            class Deep extends Disk { public static override make() {}
            stop() {} }
            class Loner { load() {} }";
        let mut code = Code::new(&[("types.ts", types), ("disk.ts", classes)]);
        code.answer(("types.ts", "extends |Store"), ("types.ts", "interface |Store"));
        code.answer(("disk.ts", "extends |Base"), ("types.ts", "class |Base"));
        code.answer(("disk.ts", "implements |Big"), ("types.ts", "interface |Big"));
        code.answer(("disk.ts", "extends |Disk"), ("disk.ts", "class |Disk"));
        let expected = [
            "disk.ts:3 -> types.ts:2",
            "disk.ts:3 -> types.ts:5",
            "disk.ts:4 -> types.ts:2",
            "disk.ts:4 -> types.ts:5",
            "disk.ts:5 -> types.ts:3",
            "disk.ts:8 -> types.ts:9",
            "disk.ts:9 -> types.ts:8",
            // Only `Disk` brings these two together.
            "types.ts:11 -> types.ts:6",
        ];
        assert_eq!(overridden(&code), expected);
    }

    #[test]
    fn a_circle_of_classes_has_an_end() {
        let code = "class A extends B { run() {} }\nclass B extends A { run() {} }";
        let mut code = Code::new(&[("a.ts", code)]);
        code.answer(("a.ts", "extends |B"), ("a.ts", "class |B"));
        code.answer(("a.ts", "extends |A"), ("a.ts", "class |A"));
        assert_eq!(overridden(&code), ["a.ts:1 -> a.ts:2", "a.ts:2 -> a.ts:1"]);
    }
}
