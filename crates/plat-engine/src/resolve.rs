//! Asks language servers where the references in the code lead.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::future::join_all;
use futures_util::{StreamExt as _, stream};
use plat_langs::{Guide, VueMapper, is_tsconfig, may_lead_inside};
use plat_lsp::{
    Answer, Batch, Change, Event, Failure, Limits, RelPath, Server, ServerSpec, StartError,
};
use plat_model::{H128, LangId, LineCol, RefKind};
use plat_syntax::{Decl, Site, SourceFile};
use tokio::sync::Mutex;

use crate::answers::lead_back;
use crate::heritage::{Heritage, type_around};
use crate::leads::Leads;
use crate::{Answers, Folder};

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
    let sessions = Sessions::default();
    let servers: Vec<_> = servers.iter().map(|server| (server, H128::ZERO)).collect();
    let answers = sessions.ask(folder, &servers, None, progress).await;
    sessions.stop().await;
    answers.with_overrides(&folder.sources, |_, _| vec![])
}

/// Language servers that keep running between searches, so that they only have to be told what is
/// new. There is at most one for each language, and all of them end when this is dropped.
///
/// Any search can be given up halfway. The next one goes on with the same servers.
pub struct Sessions {
    running: BTreeMap<LangId, Mutex<Option<Session>>>,
}

impl Default for Sessions {
    fn default() -> Self {
        Sessions { running: LangId::ALL.map(|lang| (lang, Mutex::default())).into() }
    }
}

impl Sessions {
    /// Asks where the references in some files lead, or in all of them. Each server comes with its
    /// setup, see [`crate::setup::setup`]. One that runs already is replaced if that has changed.
    pub(crate) async fn ask(
        &self,
        folder: &Folder,
        servers: &[(&LanguageServer, H128)],
        files: Option<&BTreeSet<RelPath>>,
        progress: impl Fn(Progress) + Sync,
    ) -> Answers {
        let jobs = servers.iter().map(|&(server, setup)| Job::new(folder, server, setup, files));
        // Those without any files have nothing to say.
        let jobs: Vec<Job> = jobs.filter(|job| files.is_none() || !job.files.is_empty()).collect();
        let of = jobs.iter().map(Job::size).sum();
        let done = AtomicUsize::new(0);
        let advance = |count| {
            let done = done.fetch_add(count, Ordering::Relaxed) + count;
            progress(Progress::Resolved { done, of });
        };
        let searches = jobs.iter().map(async |job| {
            let mut session = self.running[&job.server.lang].lock().await;
            (job.server.lang, job.run(&mut session, &progress, &advance).await)
        });

        let mut answers = Answers::default();
        for (lang, result) in join_all(searches).await {
            match result {
                Ok((by_file, problems)) => {
                    answers.by_file.extend(by_file);
                    answers.problems.push((lang, problems));
                }
                Err(error) => answers.failures.push((lang, error)),
            }
        }
        answers
    }

    /// Ends all servers. The next search starts new ones.
    pub async fn stop(&self) {
        let stop = async |session: &Mutex<Option<Session>>| {
            if let Some(Session { server, .. }) = session.lock().await.take() {
                server.stop().await;
            }
        };
        join_all(self.running.values().map(stop)).await;
    }
}

/// A running server, and what it has been told.
struct Session {
    server: Server,
    guide: Guide,
    /// Stands for all that it depends on besides the source files.
    setup: H128,
    /// Every source file, by what was in it.
    files: BTreeMap<RelPath, H128>,
    /// Config files that it sees another way than they are on the disk.
    configs: BTreeMap<RelPath, String>,
    /// Whether some of those were only for files that no config covers, and would get in the way of
    /// others.
    has_strays: bool,
    /// Whether it runs in place of one that [`Leads`] were too much for.
    is_careful: bool,
}

/// What to ask one server.
struct Job<'a> {
    folder: &'a Folder,
    server: &'a LanguageServer,
    setup: H128,
    files: BTreeMap<&'a RelPath, &'a SourceFile>,
    /// Whether that is all there is in its language.
    is_all: bool,
    bases: Bases<'a>,
    leads: Option<Leads<'a>>,
}

type OfOne = (BTreeMap<RelPath, Vec<Option<Answer>>>, Vec<String>);

impl<'a> Job<'a> {
    /// About some files, as far as they are still there and the server is one for them, or about
    /// all of them.
    fn new(
        folder: &'a Folder,
        server: &'a LanguageServer,
        setup: H128,
        files: Option<&BTreeSet<RelPath>>,
    ) -> Job<'a> {
        let is_asked = |file: &RelPath| files.is_none_or(|files| files.contains(file));
        let asked = folder.sources_in(server.lang).filter(|(file, _)| is_asked(file)).collect();
        let bases = bases(folder, server.lang, files);
        let leads = (server.lang == LangId::TypeScript).then(|| Leads::new(folder));
        let leads = leads.filter(|leads| !leads.is_empty());
        Job { folder, server, setup, files: asked, is_all: files.is_none(), bases, leads }
    }

    fn size(&self) -> usize {
        let sites = self.files.values().map(|source| source.facts.sites.len());
        sites.chain(self.bases.iter().map(|(_, sites)| sites.len())).sum()
    }

    async fn run(
        &self,
        session: &mut Option<Session>,
        progress: &(impl Fn(Progress) + Sync),
        advance: &(impl Fn(usize) + Sync),
    ) -> Result<OfOne, ResolveError> {
        if self.server.lang == LangId::CSharp && self.folder.projects.is_empty() {
            return Err(ResolveError::NoProject);
        }
        if self.leads.is_none() || session.as_ref().is_some_and(|session| session.is_careful) {
            return self.search(session, None, progress, advance).await;
        }
        // The server was not made for configs that are not on the disk, and has crashed on some. If
        // it does, we do without them.
        let counted = AtomicUsize::new(0);
        let count = |more| {
            counted.fetch_add(more, Ordering::Relaxed);
            advance(more);
        };
        let is_gone =
            |answer: &Option<Answer>| matches!(answer, Some(Answer::Failed(Failure::Gone)));
        match self.search(session, self.leads.as_ref(), progress, &count).await {
            Err(ResolveError::Failed(Failure::Gone)) => {}
            Ok((by_file, _)) if by_file.values().flatten().any(is_gone) => {}
            result => return result,
        }
        let count_new = |more: usize| {
            let less = |counted: usize| Some(counted.saturating_sub(more));
            let before = counted.try_update(Ordering::Relaxed, Ordering::Relaxed, less);
            advance(more.saturating_sub(before.unwrap_or_default()));
        };
        self.search(session, None, progress, &count_new).await
    }

    async fn search(
        &self,
        session: &mut Option<Session>,
        leads: Option<&Leads<'_>>,
        progress: &(impl Fn(Progress) + Sync),
        advance: &(impl Fn(usize) + Sync),
    ) -> Result<OfOne, ResolveError> {
        let Job { folder, server, .. } = *self;
        let Session { server: running, guide, has_strays, .. } =
            self.connect(session, leads).await?;
        let client = running.client();
        let names = names(folder.sources_in(server.lang).map(|(_, source)| source));
        let question = |file: RelPath| {
            let source = self.files[&file];
            let is_asked = |site: &Site| match (site.kind, site.owner) {
                // The server knows what type the object has to be. For the members of a type, it
                // only knows the other direction, see below.
                (RefKind::Override, Some(member)) => {
                    type_around(&source.facts, &source.facts.decls[member as usize]).is_none()
                }
                (kind, _) => may_lead_inside(server.lang, kind, site.span.of(&source.text), &names),
            };
            let position = |site: &Site| {
                is_asked(site).then(|| source.lines.utf16(&source.text, site.span.start))
            };
            let asked: Vec<Option<LineCol>> = source.facts.sites.iter().map(position).collect();
            let positions = asked.iter().flatten().copied().collect();
            (Batch { file, content: source.content, positions }, asked)
        };

        let mut tour = guide.plan(self.files.keys().copied(), folder.configs.keys());
        let mut by_file: BTreeMap<RelPath, Vec<Option<Answer>>> = BTreeMap::new();
        let mut is_ready = false;
        loop {
            if let Some(leads) = leads {
                let configs = leads.for_strays(tour.strays().iter());
                *has_strays |= !configs.is_empty();
                client.sync(in_order(folder, &configs)).await;
            }
            let Some(files) = guide.next(&mut tour, &folder.sources).await? else { break };
            if !is_ready {
                client.ready().await?;
                progress(Progress::Ready(server.lang));
                is_ready = true;
            }
            let questions: Vec<_> = files.into_iter().map(question).collect();
            let mut answers = stream::iter(questions)
                .map(async |(batch, asked)| (client.definitions(&batch).await, batch.file, asked))
                .buffer_unordered(FILES_AT_ONCE);
            while let Some((answers, file, asked)) = answers.next().await {
                let answers = answers.expect("nobody changes a file while this runs");
                let mut answers = answers.into_iter();
                advance(asked.len());
                let answers =
                    asked.iter().map(|asked| asked.and_then(|_| answers.next())).collect();
                by_file.insert(file, answers);
            }
        }

        let question = |(file, sites): &(&RelPath, Vec<usize>)| {
            let source = &folder.sources[*file];
            let start = |&site: &usize| source.facts.sites[site].span.start;
            let positions = sites.iter().map(|site| source.lines.utf16(&source.text, start(site)));
            let positions = positions.collect();
            (Batch { file: (*file).clone(), content: source.content, positions }, sites.clone())
        };
        let questions: Vec<_> = self.bases.iter().map(question).collect();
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
        Ok((by_file, problems))
    }

    /// Gets a server that knows all files as they are now. That is the one that runs already, unless
    /// it cannot be told what is new.
    async fn connect<'s>(
        &self,
        session: &'s mut Option<Session>,
        leads: Option<&Leads<'_>>,
    ) -> Result<&'s mut Session, ResolveError> {
        let Job { folder, server, setup, .. } = *self;
        let configs = self.configs(leads);
        let files = folder.sources_in(server.lang);
        let files: BTreeMap<RelPath, H128> =
            files.map(|(file, source)| (file.clone(), source.content)).collect();
        let goes_on = |running: &&mut Session| {
            let has_new = || changes(&running.files, &files).any(|(_, it)| it != Event::Changed);
            running.server.client().status().borrow().gone.is_none()
                && running.setup == setup
                && running.configs == configs
                && !(running.has_strays && self.is_all)
                // It loads each project once, with all the files in it.
                && !(server.lang == LangId::CSharp && has_new())
        };
        if session.as_mut().is_some_and(|running| goes_on(&running)) {
            let running = session.as_mut().expect("it was just there");
            let changes: Vec<_> = changes(&running.files, &files).collect();
            running.guide.follow(&changes, &folder.sources).await;
            running.files = files;
            return Ok(running);
        }
        if let Some(Session { server, .. }) = session.take() {
            // If it is not asked to, it leaves programs behind that it has started. Nobody has to
            // wait for it, and it must not matter if somebody gives up waiting for the new one.
            tokio::spawn(server.stop());
        }
        let mut spec = server.spec.clone();
        if let Some(mapper) = &server.mapper {
            mapper.add_to(&mut spec);
        }
        let running = Server::start(&spec, folder.workspace.clone(), Limits::default()).await?;
        let client = running.client().clone();
        // Before the code, so that the server knows what to do with it.
        client.sync(in_order(folder, &configs)).await;
        let projects = folder.projects.keys();
        let guide = Guide::new(client, server.lang, &folder.sources, projects).await;
        let is_careful = leads.is_none() && self.leads.is_some();
        let has_strays = false;
        let running =
            Session { server: running, guide, setup, files, configs, has_strays, is_careful };
        Ok(session.insert(running))
    }

    /// Config files that the server has to see another way than they are on the disk.
    fn configs(&self, leads: Option<&Leads<'_>>) -> BTreeMap<RelPath, String> {
        let folder = self.folder;
        let mut configs = leads.map(|leads| leads.for_all(folder)).unwrap_or_default();
        if let Some(mapper) = &self.server.mapper {
            for (file, text) in &folder.configs {
                configs.entry(file.clone()).or_insert_with(|| text.clone());
            }
            for (_, text) in configs.iter_mut().filter(|(file, _)| is_tsconfig(file.as_str())) {
                if let Some(configured) = mapper.configure(text) {
                    *text = configured;
                }
            }
        }
        configs
    }
}

/// What has happened to the files of a folder, given what was in them before and is in them now.
fn changes(
    before: &BTreeMap<RelPath, H128>,
    now: &BTreeMap<RelPath, H128>,
) -> impl Iterator<Item = (RelPath, Event)> {
    let gone = before.keys().filter(|file| !now.contains_key(*file));
    let gone = gone.map(|file| (file.clone(), Event::Deleted));
    gone.chain(now.iter().filter_map(|(file, content)| match before.get(file) {
        Some(known) if known == content => None,
        Some(_) => Some((file.clone(), Event::Changed)),
        None => Some((file.clone(), Event::Created)),
    }))
}

/// How to show config files to TypeScript's server that are different from those on the disk, or not
/// there at all.
fn in_order(folder: &Folder, configs: &BTreeMap<RelPath, String>) -> Vec<Change> {
    let show = |file: &RelPath, text: &str| Change::Text {
        file: file.clone(),
        language: "jsonc",
        text: text.to_owned(),
    };
    let (mut real, made_up): (Vec<_>, Vec<_>) =
        configs.iter().partition(|(file, _)| folder.configs.contains_key(*file));
    // The server loads the whole project of a `tsconfig.json` as soon as it is opened. We will come
    // to each one later, so they are empty at first. The outer ones go first, because it looks at
    // them as well.
    real.sort_by_key(|(file, _)| file.as_str().matches('/').count());
    let empty = real.iter().map(|(file, _)| show(file, r#"{ "files": [] }"#));
    // It only finds what we made up if that is there before the first one that refers to it.
    let texts = made_up.iter().chain(&real).map(|(file, text)| show(file, text));
    empty.chain(texts).collect()
}

/// Members of types that may be implemented or overridden, by the position of their site in the
/// facts of each file.
type Bases<'a> = Vec<(&'a RelPath, Vec<usize>)>;

/// Which of them to ask a server about, to know what the members in some files implement or
/// override, or in all of them. None for TypeScript, see [`crate::overrides::overrides`].
fn bases<'a>(folder: &'a Folder, lang: LangId, files: Option<&BTreeSet<RelPath>>) -> Bases<'a> {
    if lang == LangId::TypeScript {
        return vec![];
    }
    let sources = || folder.sources_in(lang);
    let overridable = Heritage::new(sources().map(|(_, source)| source)).overridable();
    fn member<'a>(source: &'a SourceFile, site: &Site) -> Option<&'a Decl> {
        let member = site.owner.filter(|_| site.kind == RefKind::Override)?;
        Some(&source.facts.decls[member as usize])
    }
    // Members that are called differently have nothing to do with those.
    let wanted: Option<HashSet<&str>> = files.map(|files| {
        let sources = sources().filter(|(file, _)| files.contains(*file));
        let members = sources.flat_map(|(_, source)| {
            source.facts.sites.iter().filter_map(|site| member(source, site))
        });
        members.map(|member| member.name.as_str()).collect()
    });
    let in_file = |(file, source): (&'a RelPath, &'a SourceFile)| {
        let is_asked = |site: &Site| {
            member(source, site).is_some_and(|member| {
                let name = member.name.as_str();
                wanted.as_ref().is_none_or(|wanted| wanted.contains(name))
                    && type_around(&source.facts, member)
                        .is_some_and(|around| overridable.contains(&(around.name.as_str(), name)))
            })
        };
        let sites = source.facts.sites.iter().enumerate().filter(|(_, site)| is_asked(site));
        (file, sites.map(|(index, _)| index).collect())
    };
    sources().map(in_file).filter(|(_, sites): &(_, Vec<usize>)| !sites.is_empty()).collect()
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
