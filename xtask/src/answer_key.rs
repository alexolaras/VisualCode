//! Where another run, or another tool, says each reference leads.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result};
use plat_lsp::RelPath;
use plat_model::{H128, LineCol, Span};
use plat_syntax::SourceFile;
use protobuf::Message as _;
use scip::types::occurrence::Typed_range;
use scip::types::{Index, Occurrence, PositionEncoding, SymbolRole};

use crate::corpus::Repo;
use crate::tools::{self, name_and_version, node_modules};

type Files = HashMap<RelPath, SourceFile>;

pub struct AnswerKey {
    /// By file and byte offset. Only targets inside the repository.
    targets: HashMap<RelPath, HashMap<u32, Vec<(RelPath, Span)>>>,
    /// Whether it contains references to local variables. No wire leads to those.
    pub has_locals: bool,
}

impl AnswerKey {
    pub fn of(repo: &Repo, files: &Files) -> Result<Self> {
        match repo.index() {
            Some(index) => AnswerKey::from_index(&index, files),
            None => AnswerKey::from_vue_tools(repo, files),
        }
    }

    /// Where the reference at `offset` leads. `None` if the other side has nothing there, or if
    /// the target is outside the repository.
    pub fn targets(&self, file: &RelPath, offset: u32) -> Option<&[(RelPath, Span)]> {
        self.targets.get(file)?.get(&offset).map(Vec::as_slice)
    }

    fn from_index(path: &Path, files: &Files) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        let index = Index::parse_from_bytes(&bytes)?;
        let mut definitions: HashMap<String, Vec<(RelPath, Span)>> = HashMap::new();
        let mut references = Vec::new();
        let mut bases: HashMap<String, Vec<String>> = HashMap::new();
        for document in index.documents {
            for symbol in document.symbols {
                let relations = symbol.relationships.into_iter();
                let relations = relations.filter(|relation| relation.is_implementation);
                bases.entry(symbol.symbol).or_default().extend(relations.map(|it| it.symbol));
            }
            let file = RelPath::new(document.relative_path.replace('\\', "/"));
            let Some(source) = files.get(&file) else { continue };
            let in_bytes = document.position_encoding.enum_value()
                == Ok(PositionEncoding::UTF8CodeUnitOffsetFromLineStart);
            for occurrence in document.occurrences {
                if occurrence.symbol.starts_with("local ") {
                    continue;
                }
                let Some(range) = range_of(&occurrence) else { continue };
                let [start, end] = range.map(|at| {
                    if in_bytes {
                        source.lines.offset_of_utf8(&source.text, at)
                    } else {
                        source.lines.offset_of_utf16(&source.text, at)
                    }
                });
                if occurrence.symbol_roles & SymbolRole::Definition as i32 != 0 {
                    let known = definitions.entry(occurrence.symbol).or_default();
                    known.push((file.clone(), Span::new(start, end)));
                } else {
                    references.push((file.clone(), start, occurrence.symbol));
                }
            }
        }
        let mut targets: HashMap<_, HashMap<_, _>> = HashMap::new();
        for (file, start, symbol) in references {
            if let Some(definitions) = definitions.get(&symbol) {
                // One name has several targets where a value can be of several types.
                let known: &mut Vec<_> = targets.entry(file).or_default().entry(start).or_default();
                known.extend_from_slice(definitions);
            }
        }
        // The name of a member leads to what it implements or overrides.
        for (symbol, bases) in bases {
            let bases = bases.iter().filter_map(|base| definitions.get(base)).flatten();
            let bases: Vec<(RelPath, Span)> = bases.cloned().collect();
            for (file, span) in definitions.get(&symbol).into_iter().flatten() {
                if !bases.is_empty() {
                    targets.entry(file.clone()).or_default().insert(span.start, bases.clone());
                }
            }
        }
        Ok(AnswerKey { targets, has_locals: false })
    }

    /// SCIP indexers cannot read Vue components. Vue's released tools can, so ask those about
    /// every reference in one.
    fn from_vue_tools(repo: &Repo, files: &Files) -> Result<Self> {
        type Position = (u32, u32);
        type Answers = HashMap<String, Vec<Vec<(String, Position, Position)>>>;

        let components = files.iter().filter(|(file, _)| file.as_str().ends_with(".vue"));
        let questions: BTreeMap<&str, Vec<Position>> = components
            .map(|(file, source)| {
                let start = |span: Span| source.lines.utf16(&source.text, span.start);
                let sites = source.facts.sites.iter().map(|site| start(site.span));
                (file.as_str(), sites.map(|at| (at.line, at.col)).collect())
            })
            .collect();
        let questions = serde_json::to_vec(&questions)?;

        let asked = H128::of(&questions).to_string();
        let version = name_and_version(tools::VUE_TOOLS[0]).1;
        let path = repo.answers(&format!("{version}-{}.json", &asked[..8]));
        if !path.exists() {
            println!("  asking Vue's released tools");
            let input = path.with_extension("questions.json");
            fs::write(&input, &questions)?;
            let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/vue-answers.mjs");
            let mut command = Command::new("node");
            command.arg(script).arg(node_modules(tools::VUE_TOOLS[0])).arg(repo.path());
            tools::run(command.arg(&input).arg(&path))?;
        }

        let mut key = AnswerKey { targets: HashMap::new(), has_locals: true };
        for (file, answers) in serde_json::from_slice::<Answers>(&fs::read(&path)?)? {
            let file = RelPath::new(file);
            let mut targets = HashMap::new();
            for (site, answer) in files[&file].facts.sites.iter().zip(answers) {
                let known: Vec<_> = answer
                    .into_iter()
                    .filter_map(|(target, start, end)| {
                        let (target, source) = files.get_key_value(target.as_str())?;
                        let offset = |(line, col)| {
                            source.lines.offset_of_utf16(&source.text, LineCol { line, col })
                        };
                        Some((target.clone(), Span::new(offset(start), offset(end))))
                    })
                    .collect();
                if !known.is_empty() {
                    targets.insert(site.span.start, known);
                }
            }
            key.targets.insert(file, targets);
        }
        Ok(key)
    }
}

/// Start and end. Newer indexes use the typed form of a range, older ones a list of numbers in
/// which a range within one line leaves out the second line number.
fn range_of(occurrence: &Occurrence) -> Option<[LineCol; 2]> {
    let numbers = match &occurrence.typed_range {
        Some(Typed_range::SingleLineRange(range)) => {
            [range.line, range.start_character, range.line, range.end_character]
        }
        Some(Typed_range::MultiLineRange(range)) => {
            [range.start_line, range.start_character, range.end_line, range.end_character]
        }
        _ => match occurrence.range[..] {
            [line, start, end] => [line, start, line, end],
            [first, start, last, end] => [first, start, last, end],
            _ => return None,
        },
    };
    let [first, start, last, end] = numbers.map(|number| u32::try_from(number).ok());
    Some([LineCol { line: first?, col: start? }, LineCol { line: last?, col: end? }])
}
