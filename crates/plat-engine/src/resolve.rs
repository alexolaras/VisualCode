use std::collections::{BTreeMap, HashMap};

use futures_util::{StreamExt as _, stream};
use plat_langs::VueMapper;
use plat_lsp::{
    Answer, Batch, Change, Failure, Joined, Limits, RelPath, Server, ServerSpec, StartError, join,
};
use plat_model::LangId;
use plat_syntax::SourceFile;

use crate::Folder;

/// Files to look up at the same time. The client limits the requests they add up to.
const FILES_AT_ONCE: usize = 32;

/// What the server said about every reference.
pub struct Answers {
    /// In the order of the sites in the facts of each file.
    by_file: BTreeMap<RelPath, Vec<Answer>>,
    /// A problem the server reported itself, such as a dependency it cannot find.
    pub warning: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Progress {
    /// The server has loaded the folder.
    Ready,
    /// References looked up so far.
    Resolved { done: usize, of: usize },
}

#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    #[error(transparent)]
    Start(#[from] StartError),
    #[error(transparent)]
    Failed(#[from] Failure),
}

/// Asks a language server where every reference leads.
///
/// The server may run code from the folder, so the user must have agreed to that.
pub async fn resolve(
    folder: &Folder,
    lang: LangId,
    mut spec: ServerSpec,
    mapper: Option<&VueMapper>,
    progress: impl Fn(Progress),
) -> Result<Answers, ResolveError> {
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
    let sources = folder.sources.iter().filter(|(file, _)| lang_of(file) == Some(lang));
    let sources: BTreeMap<&RelPath, &SourceFile> = sources.collect();
    let texts: Vec<_> =
        sources.iter().map(|(file, source)| (*file, source.text.as_str())).collect();
    plat_langs::introduce(client, lang, &texts).await?;
    client.ready().await?;
    progress(Progress::Ready);

    let of = sources.values().map(|source| source.facts.sites.len()).sum();
    let mut done = 0;
    let mut by_file = BTreeMap::new();
    let batch = |(file, source): (&RelPath, &SourceFile)| {
        let start = |site: &plat_syntax::Site| source.lines.utf16(&source.text, site.span.start);
        let positions = source.facts.sites.iter().map(start).collect();
        Batch { file: file.clone(), content: source.content, positions }
    };
    let batches: Vec<Batch> = sources.into_iter().map(batch).collect();
    let mut answers = stream::iter(batches)
        .map(async |batch| (client.definitions(&batch).await, batch.file))
        .buffer_unordered(FILES_AT_ONCE);
    while let Some((answers, file)) = answers.next().await {
        let answers = answers.expect("nobody changes a file while this runs");
        done += answers.len();
        progress(Progress::Resolved { done, of });
        by_file.insert(file, answers);
    }
    drop(answers);
    let warning = client.status().borrow().warning.clone();
    server.stop().await;
    Ok(Answers { by_file, warning })
}

impl Answers {
    /// Where a reference leads, by its position among the sites of its file.
    ///
    /// Usually to one place. To none if the server knows nothing or failed.
    pub fn targets(
        &self,
        file: &RelPath,
        site: usize,
        sources: &HashMap<RelPath, SourceFile>,
    ) -> Vec<Joined> {
        let targets = |file: &RelPath, site: usize| {
            let answer = self.by_file.get(file).map(|answers| &answers[site]);
            let locations = match answer {
                Some(Answer::Found(locations)) => locations.as_slice(),
                Some(Answer::NotFound | Answer::Failed(_)) | None => &[],
            };
            locations.iter().map(|location| join(location, sources))
        };
        let follow = |target| match target {
            Joined::Alias(file, site) => targets(&file, site as usize).collect(),
            target => vec![target],
        };
        targets(file, site).flat_map(follow).collect()
    }

    /// The answers about each file, in the order of its sites.
    pub fn by_file(&self) -> impl Iterator<Item = (&RelPath, &[Answer])> {
        self.by_file.iter().map(|(file, answers)| (file, answers.as_slice()))
    }
}

fn lang_of(file: &RelPath) -> Option<LangId> {
    Some(plat_syntax::Grammar::for_path(file.as_str())?.lang())
}
