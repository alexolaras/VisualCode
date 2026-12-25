//! Groups for containers with so many blocks that nobody can take them in.
//!
//! A group holds blocks of one kind whose names begin alike, or lie next to each other in the
//! alphabet. It is a rule for what belongs there, and that rule is its key. So it is saved with the
//! map, and the groups of a container never change by themselves: a new block joins the one that it
//! fits, and nothing else moves. Wires have no say, because they change all the time.

use std::collections::{BTreeMap, HashMap};
use std::slice;

use plat_model::{
    DescKind, Descriptor, LangId, Name, Node, NodeId, NodeKind, SymbolKey, TypeFlavor,
};
use plat_store::Saved;

use crate::Graph;
use crate::graph::Group;
use crate::places::is_kept;

/// Containers with more blocks than this get groups.
const MANY: usize = 60;
/// A group should not have more than this, unless there would be too many groups.
const FULL: usize = 40;
/// Fewer blocks than this are not worth a group.
const FEW: usize = 5;

/// Kinds of blocks that do not share a group.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Part {
    Packages,
    Folders,
    Files,
    Namespaces,
    Types,
    Functions,
    Fields,
    Variables,
}

/// What belongs to a group.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Rule {
    part: Part,
    names: Names,
}

/// Names are compared as [`spell`] writes them.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Names {
    /// Those that begin with these words, unless another group asks for more words that fit.
    Like(String),
    /// Those from here on in the alphabet, up to where the next such group begins. Only names that
    /// are not [`Names::Like`] any others.
    From(String),
}

/// A block that may go into a group.
struct Member {
    id: NodeId,
    part: Part,
    name: Name,
    words: String,
}

/// Puts groups into the containers that need them, or had them before. Also returns the block for
/// each one that was saved, if it is still there.
///
/// Containers that were on the map keep the groups they had, or had none. Otherwise everything in
/// them would move just because of one more block.
pub(crate) fn recall(graph: Graph, saved: &Saved) -> (Graph, Vec<Option<NodeId>>) {
    let keys: HashMap<String, NodeId> =
        graph.ids().map(|id| (graph.node(id).key.to_string(), id)).collect();
    let mut nodes: Vec<Option<NodeId>> =
        saved.blocks.iter().map(|block| keys.get(&block.key).copied()).collect();
    let mut earlier = Earlier::new(&graph, saved, &nodes);

    let mut groups: BTreeMap<NodeId, Vec<Group>> = BTreeMap::new();
    // For each group that was saved, its container and its position there.
    let mut again: Vec<(usize, NodeId, usize)> = Vec::new();
    for container in graph.ids() {
        let known = earlier.rules(container);
        let is_large = graph.children(container).len() > MANY;
        if !known.as_ref().map_or(is_large, |rules| !rules.is_empty()) {
            continue;
        }
        let members = members(&graph, container);
        let (rules, numbers): (Vec<Rule>, Vec<Option<usize>>) = match known {
            Some(known) => known.into_iter().map(|(rule, number)| (rule, Some(number))).unzip(),
            None => rules(&members).into_iter().map(|rule| (rule, None)).unzip(),
        };
        let found = groups.entry(container).or_default();
        let sorted = Sorted::new(&rules, &members);
        for ((rule, number), members) in rules.iter().zip(numbers).zip(sorted.groups) {
            if members.is_empty() {
                continue;
            }
            again.extend(number.map(|number| (number, container, found.len())));
            let around = graph.node(container);
            let mut key = around.key.clone();
            key.path.push(Descriptor { kind: DescKind::Group, name: rule.text() });
            let name = label(rule, &rules, &members, around);
            found.push(Group { key, name, members: members.iter().map(|it| it.id).collect() });
        }
    }

    let (graph, moved) = graph.grouped(&groups);
    nodes.iter_mut().flatten().for_each(|id| *id = moved[id.index()]);
    for (number, container, position) in again {
        nodes[number] = Some(NodeId(moved[container.index()].0 + 1 + position as u32));
    }
    (graph, nodes)
}

/// Whether a container would be easier to read with other groups than it has now. That happens once
/// its code has changed a lot.
pub(crate) fn is_outgrown(graph: &Graph, container: NodeId) -> bool {
    let children = graph.children(container);
    let groups = || children.iter().filter(|&&id| graph.node(id).kind == NodeKind::Group);
    let has_groups = groups().next().is_some();
    let is_group = graph.node(container).kind == NodeKind::Group;
    if is_group || children.len() <= MANY && !has_groups {
        return false;
    }
    let members = members(graph, container);
    let sizes = groups().map(|&group| graph.children(group).len());
    let now = sizes.max().unwrap_or(0).max(children.len());
    let is_better = || Sorted::new(&rules(&members), &members).largest() < now;
    has_groups && members.len() <= MANY / 2 || now > MANY && is_better()
}

/// Takes the places of the contents of a container out of a saved map, and also its groups if it
/// would be easier to read with others.
pub(crate) fn forget(saved: &mut Saved, graph: &Graph, container: NodeId) {
    let is_outgrown = is_outgrown(graph, container);
    // Blocks that are on the map come first there. The others may still get their places back.
    let current = graph.ids().count();
    for (number, block) in saved.blocks.iter_mut().enumerate() {
        if block.container != Some(container.0) {
            continue;
        }
        if number < current {
            block.place = None;
        }
        if is_outgrown && Rule::of_key(&block.key).is_some() {
            // Too long ago for anyone to remember.
            block.gone = Some(0);
        }
    }
}

/// The contents of a container, whether they are in groups or not.
fn members(graph: &Graph, container: NodeId) -> Vec<Member> {
    let around = graph.node(container);
    let member = |&id: &NodeId| {
        let node = graph.node(id);
        let words = spell(&node.name).into_iter().map(|(letter, _)| letter).collect();
        Member { id, part: Part::of(node, around), name: node.name.clone(), words }
    };
    let contents = graph.children(container).iter().flat_map(|id| match graph.node(*id).kind {
        NodeKind::Group => graph.children(*id),
        _ => slice::from_ref(id),
    });
    contents.map(member).collect()
}

/// Groups as they were the last time.
struct Earlier {
    /// By the position of their container in the list of saved blocks: the rules, and their own
    /// positions there.
    rules: HashMap<u32, Vec<(Rule, usize)>>,
    /// For each container now, the one that most of its contents were in.
    usual: HashMap<NodeId, u32>,
}

impl Earlier {
    fn new(graph: &Graph, saved: &Saved, nodes: &[Option<NodeId>]) -> Earlier {
        let mut rules: HashMap<u32, Vec<(Rule, usize)>> = HashMap::new();
        // The container of each group, unless nobody should remember that group any more.
        let mut around: HashMap<u32, Option<u32>> = HashMap::new();
        for (number, block) in saved.blocks.iter().enumerate() {
            let Some(rule) = Rule::of_key(&block.key) else { continue };
            let container = block.container.filter(|_| is_kept(block));
            around.insert(number as u32, container);
            if let Some(container) = container {
                rules.entry(container).or_default().push((rule, number));
            }
        }
        rules.values_mut().for_each(|rules| rules.sort_unstable());

        // Not always the same container: if a package has a single folder, its files are shown
        // without that folder around them.
        let mut counts: HashMap<NodeId, BTreeMap<u32, usize>> = HashMap::new();
        for (block, node) in saved.blocks.iter().zip(nodes) {
            let parent = node.and_then(|id| graph.node(id).parent);
            let container = block.container.filter(|_| block.place.is_some());
            let container = container.and_then(|it| around.get(&it).copied().unwrap_or(Some(it)));
            if let (Some(parent), Some(container)) = (parent, container) {
                *counts.entry(parent).or_default().entry(container).or_default() += 1;
            }
        }
        let usual = |counts: BTreeMap<u32, usize>| {
            counts.into_iter().max_by_key(|&(_, count)| count).map(|(container, _)| container)
        };
        let usual = counts.into_iter().filter_map(|(id, counts)| Some((id, usual(counts)?)));
        Earlier { usual: usual.collect(), rules }
    }

    /// The groups that a container had, or `None` if it is new. Takes them, so that no other
    /// container gets the same.
    fn rules(&mut self, container: NodeId) -> Option<Vec<(Rule, usize)>> {
        Some(self.rules.remove(self.usual.get(&container)?).unwrap_or_default())
    }
}

/// Which members belong where.
struct Sorted<'a> {
    /// One for each rule.
    groups: Vec<Vec<&'a Member>>,
    loose: usize,
}

impl<'a> Sorted<'a> {
    fn new(rules: &[Rule], members: &'a [Member]) -> Sorted<'a> {
        let mut sorted = Sorted { groups: vec![Vec::new(); rules.len()], loose: 0 };
        for member in members {
            let fitting = rules.iter().enumerate().filter(|(_, rule)| rule.fits(member));
            // Whatever asks for more is the better fit, and words are better than the alphabet.
            let best = fitting.max_by_key(|(_, rule)| match &rule.names {
                Names::Like(words) => (true, words),
                Names::From(words) => (false, words),
            });
            match best {
                Some((index, _)) => sorted.groups[index].push(member),
                None => sorted.loose += 1,
            }
        }
        sorted
    }

    /// The number of blocks in the largest of the scopes that this makes.
    fn largest(&self) -> usize {
        let groups = self.groups.iter().map(Vec::len);
        let outside = self.loose + groups.clone().filter(|&size| size > 0).count();
        groups.max().unwrap_or(0).max(outside)
    }
}

/// Finds good groups for the contents of a container. None, if it can do without.
fn rules(members: &[Member]) -> Vec<Rule> {
    let mut rules = Vec::new();
    if members.len() <= MANY {
        return rules;
    }
    let mut parts: BTreeMap<Part, Vec<&str>> = BTreeMap::new();
    for member in members {
        parts.entry(member.part).or_default().push(&member.words);
    }
    for (part, names) in parts {
        let few = FEW.max(names.len() / 30);
        let mut families = Families { few, full: FULL.max(few), found: Vec::new() };
        let mut left = names;
        if left.len() > families.full {
            left = families.split_off(left, 1);
        }
        let Families { full, found, .. } = families;
        rules.extend(found.into_iter().map(|words| Rule { part, names: Names::Like(words) }));
        if left.len() >= few {
            left.sort_unstable();
            let bounds = bounds(&left, full).into_iter();
            rules.extend(bounds.map(|words| Rule { part, names: Names::From(words) }));
        }
    }
    rules.sort_unstable();
    rules
}

/// Words that a good number of names begin with.
struct Families {
    few: usize,
    full: usize,
    found: Vec<String>,
}

impl Families {
    /// Finds families that share so many words, or more. Returns the names that are in none.
    fn split_off<'a>(&mut self, names: Vec<&'a str>, words: usize) -> Vec<&'a str> {
        let all = names.len();
        let mut left = Vec::new();
        let mut families: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for name in names {
            match first_words(name, words) {
                Some(start) => families.entry(start).or_default().push(name),
                None => left.push(name),
            }
        }
        for (start, mut names) in families {
            if names.len() > self.full {
                names = self.split_off(names, words + 1);
                // If almost all names begin like this, it says nothing about them. But names that
                // are all the same cannot be told apart anyway, so they had better not be in the
                // way of others.
                let is_vague = names.len() > self.full || names.len() * 5 > all * 4;
                if is_vague && names.iter().any(|name| *name != start) {
                    left.extend(names);
                    continue;
                }
            }
            if names.len() >= self.few {
                self.found.push(start.to_owned());
            } else {
                left.extend(names);
            }
        }
        left
    }
}

fn first_words(name: &str, words: usize) -> Option<&str> {
    match name.match_indices(' ').nth(words - 1) {
        Some((end, _)) => Some(&name[..end]),
        None => (name.split(' ').count() == words && !name.is_empty()).then_some(name),
    }
}

/// Cuts a sorted list into parts of about the same size, and returns where each begins. The cuts
/// are where neighbours differ early, so that a few letters tell the parts apart.
fn bounds(names: &[&str], full: usize) -> Vec<String> {
    let parts = names.len().div_ceil(full);
    let mut bounds = vec![String::new()];
    for part in 1..parts {
        let ideal = part * names.len() / parts;
        let slack = names.len() / parts / 4;
        let letters = |&at: &usize| shared(names[at - 1], names[at]) + 1;
        let cuts = (ideal - slack..=ideal + slack).filter(|&at| names[at - 1] != names[at]);
        if let Some(at) = cuts.min_by_key(|at| (letters(at), at.abs_diff(ideal))) {
            bounds.push(names[at].chars().take(letters(&at)).collect());
        }
    }
    bounds
}

/// With how many letters both begin.
fn shared(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count()
}

impl Rule {
    fn fits(&self, member: &Member) -> bool {
        self.part == member.part
            && match &self.names {
                Names::Like(words) => {
                    let rest = member.words.strip_prefix(words.as_str());
                    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                }
                Names::From(words) => member.words >= *words,
            }
    }

    /// The name in the key of the group. Never change how old ones are written.
    fn text(&self) -> Name {
        let part = self.part.as_str();
        match &self.names {
            Names::Like(words) => format!("{part}:{words}*").into(),
            Names::From(words) => format!("{part}:{words}-").into(),
        }
    }

    fn parse(text: &str) -> Option<Rule> {
        let (part, names) = text.split_once(':')?;
        let part = Part::ALL.into_iter().find(|known| known.as_str() == part)?;
        let names = match (names.strip_suffix('*'), names.strip_suffix('-')) {
            (Some(words), _) => Names::Like(words.to_owned()),
            (_, Some(words)) => Names::From(words.to_owned()),
            _ => return None,
        };
        Some(Rule { part, names })
    }

    /// The rule in the text form of a key, if that is the key of a group.
    fn of_key(key: &str) -> Option<Rule> {
        // Few are, and reading all of them would take a moment.
        let key: SymbolKey = key.contains('~').then(|| key.parse().ok())??;
        let last = key.path.last().filter(|last| last.kind == DescKind::Group)?;
        Rule::parse(&last.name)
    }
}

/// What the map calls a group, such as `get… methods` or `A–F methods`. `members` must not be
/// empty.
fn label(rule: &Rule, rules: &[Rule], members: &[&Member], around: &Node) -> Name {
    let what = rule.part.title(around);
    let mut members = members.to_vec();
    members.sort_unstable_by_key(|member| (&member.words, member.id));
    let [first, last] = [members[0], members[members.len() - 1]];
    let start = match &rule.names {
        Names::Like(words) => {
            // The way that most of them write it.
            let mut spellings: BTreeMap<String, usize> = BTreeMap::new();
            for member in members {
                *spellings.entry(member.begin(words.chars().count())).or_default() += 1;
            }
            let usual = spellings.into_iter().max_by_key(|&(_, count)| count);
            return format!("{}… {what}", usual.map(|(text, _)| text).unwrap_or_default()).into();
        }
        Names::From(start) => start,
    };

    let others = || rules.iter().filter(|other| other.part == rule.part && *other != rule);
    let bounds = others().filter_map(|other| match &other.names {
        Names::From(words) => Some(words),
        Names::Like(_) => None,
    });
    let bounds: Vec<&String> = bounds.collect();
    if bounds.is_empty() {
        return match others().next() {
            Some(_) => format!("Other {what}").into(),
            None => format!("{}{}", what[..1].to_uppercase(), &what[1..]).into(),
        };
    }
    // As many letters as it takes to tell the two ends apart, and from the groups next to them.
    let next = bounds.into_iter().filter(|bound| *bound > start).min();
    let apart = shared(&first.words, &last.words) + 1;
    let from = first.begin(apart.max(start.chars().count()));
    let to = last.begin(apart.max(next.map_or(1, |next| shared(&last.words, next) + 1)));
    match from == to {
        true => format!("{from}… {what}").into(),
        false => format!("{from}–{to} {what}").into(),
    }
}

impl Member {
    /// The beginning of the name, as it is in the code.
    fn begin(&self, letters: usize) -> String {
        let spelled = spell(&self.name);
        // Not only up to the space.
        let is_space = |at: usize| spelled.get(at).is_some_and(|&(letter, _)| letter == ' ');
        let last = if is_space(letters - 1) { letters } else { letters - 1 };
        let Some(&(_, end)) = spelled.get(last).or(spelled.last()) else {
            return self.name.to_string();
        };
        let start = self.name.find(char::is_alphanumeric).unwrap_or(0);
        let text = &self.name[start..end];
        if text.chars().count() == 1 { text.to_uppercase() } else { text.to_owned() }
    }
}

/// The letters and digits of a name in lower case, with a space between words, and where each of
/// them ends in the name. `getURLParts`, `get_url_parts` and `GetUrlParts` are all the same.
fn spell(name: &str) -> Vec<(char, usize)> {
    let mut spelled: Vec<(char, usize)> = Vec::new();
    let mut before = ' ';
    let mut letters = name.char_indices().peekable();
    while let Some((at, letter)) = letters.next() {
        if letter.is_alphanumeric() {
            // The last capital in a row belongs to the next word.
            let is_last = letters.peek().is_some_and(|(_, next)| next.is_lowercase());
            let is_capital = letter.is_uppercase() && (!before.is_uppercase() || is_last);
            if is_capital || !before.is_alphanumeric() {
                let space = spelled.last().map(|&(_, end)| (' ', end));
                spelled.extend(space);
            }
            let end = at + letter.len_utf8();
            spelled.extend(letter.to_lowercase().map(|letter| (letter, end)));
        }
        before = letter;
    }
    spelled
}

impl Part {
    const ALL: [Part; 8] = [
        Part::Packages,
        Part::Folders,
        Part::Files,
        Part::Namespaces,
        Part::Types,
        Part::Functions,
        Part::Fields,
        Part::Variables,
    ];

    fn of(node: &Node, around: &Node) -> Part {
        match node.kind {
            NodeKind::Workspace | NodeKind::Package | NodeKind::External | NodeKind::Group => {
                Part::Packages
            }
            NodeKind::Folder => Part::Folders,
            NodeKind::Module if node.key.lang == LangId::CSharp => Part::Namespaces,
            // A namespace, as opposed to a file.
            NodeKind::Module if around.kind == NodeKind::Module => Part::Namespaces,
            NodeKind::Module => Part::Files,
            NodeKind::Type(_) => Part::Types,
            NodeKind::Callable(_) | NodeKind::Macro => Part::Functions,
            NodeKind::Field => Part::Fields,
            NodeKind::Value => Part::Variables,
        }
    }

    /// For keys.
    fn as_str(self) -> &'static str {
        match self {
            Part::Packages => "packages",
            Part::Folders => "folders",
            Part::Files => "files",
            Part::Namespaces => "namespaces",
            Part::Types => "types",
            Part::Functions => "functions",
            Part::Fields => "fields",
            Part::Variables => "variables",
        }
    }

    /// What people call them, in a container of this kind.
    fn title(self, around: &Node) -> &'static str {
        match (self, around.kind, around.key.lang) {
            (Part::Functions, NodeKind::Type(_), _) => "methods",
            (Part::Fields, NodeKind::Type(TypeFlavor::Enum), _) => "members",
            (Part::Fields, _, LangId::TypeScript) => "properties",
            (Part::Fields, _, LangId::CSharp) => "fields and properties",
            _ => self.as_str(),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn member(part: Part, name: &str) -> Member {
        let words = spell(name).into_iter().map(|(letter, _)| letter).collect();
        Member { id: NodeId(0), part, name: name.into(), words }
    }

    /// The groups for the methods of a class, with how many each has.
    fn groups(names: &[&str]) -> Vec<(String, usize)> {
        let around = Node {
            key: "typescript:shop:Shop#".parse().unwrap(),
            parent: None,
            kind: NodeKind::Type(TypeFlavor::Class),
            name: "Shop".into(),
            lines: 0,
        };
        let members: Vec<Member> = names.iter().map(|name| member(Part::Functions, name)).collect();
        let rules = rules(&members);
        let sorted = Sorted::new(&rules, &members);
        let groups = rules.iter().zip(&sorted.groups);
        groups
            .map(|(rule, group)| (label(rule, &rules, group, &around).into(), group.len()))
            .collect()
    }

    /// Names that differ in the letter after `start`, or in the two after it.
    fn many(start: &str, count: usize) -> Vec<String> {
        let letters = || (b'A'..=b'Z').map(char::from);
        let names = letters().flat_map(|a| letters().map(move |b| (a, b.to_ascii_lowercase())));
        let mut names: Vec<_> = names.map(|(a, b)| format!("{start}{a}{b}")).collect();
        // Spread over the alphabet.
        let step = names.len() / count;
        names = names.into_iter().step_by(step).take(count).collect();
        names
    }

    #[test]
    fn names_are_made_of_words() {
        let words = |name| spell(name).into_iter().map(|(letter, _)| letter).collect::<String>();
        assert_eq!(words("getURLParts"), "get url parts");
        assert_eq!(words("GET_URL_PARTS"), "get url parts");
        assert_eq!(words("IUserRepository"), "i user repository");
        assert_eq!(words("woff2Bindings"), "woff2 bindings");
        assert_eq!(words("App.arrowText.ts"), "app arrow text ts");
        assert_eq!(words("__größeÄndern"), "größe ändern");
        assert_eq!(words("_"), "");
        assert_eq!(member(Part::Functions, "_getURLParts").begin(5), "getU");
    }

    #[test]
    fn groups_say_what_is_in_them() {
        let test = |parts: &[(&str, usize)]| {
            let names: Vec<String> =
                parts.iter().flat_map(|&(start, count)| many(start, count)).collect();
            groups(&names.iter().map(String::as_str).collect::<Vec<_>>())
        };
        let expect = |groups: &[(&str, usize)]| -> Vec<(String, usize)> {
            groups.iter().map(|&(name, size)| (name.to_owned(), size)).collect()
        };
        assert_eq!(test(&[("get", 30), ("is", 30)]), [], "few enough for a single scope");
        assert_eq!(
            test(&[("get", 30), ("is", 20), ("", 26)]),
            expect(&[("get… methods", 30), ("is… methods", 20), ("Other methods", 26)]),
        );
        // A family that is too large is split where its names differ.
        assert_eq!(
            test(&[("get", 52), ("", 26)]),
            expect(&[("A–getP methods", 39), ("getQ–Z methods", 39)]),
        );
        // Saying that all of them begin with `I` would not help.
        assert_eq!(test(&[("I", 78)]), expect(&[("IA–IL methods", 39), ("IM–IX methods", 39)]));
        // Too few for a group.
        assert_eq!(test(&[("get", 35), ("is", 30), ("x", 3)]).len(), 2);
    }

    #[test]
    fn names_that_are_all_the_same_do_not_ask_for_groups_forever() {
        assert_eq!(groups(&["add"; 100]), [("add… methods".to_owned(), 100)]);
        let mut names = vec!["data"; 80];
        names.extend(["Close", "close_all", "Open", "openAll", "OPEN_ONE", "OpenTwo"]);
        let expected = [("data… methods".to_owned(), 80), ("Other methods".to_owned(), 6)];
        assert_eq!(groups(&names), expected);
    }

    #[test]
    fn a_group_is_written_like_most_of_its_members() {
        let other = many("", 60);
        let mut names = vec!["item_a", "ItemB", "ItemC", "ITEM_D", "ItemE"];
        names.extend(other.iter().map(String::as_str));
        assert_eq!(groups(&names)[0], ("Item… methods".to_owned(), 5));
    }

    fn names() -> impl Strategy<Value = Vec<String>> {
        let word = prop::sample::select(vec![
            "Get", "Set", "Is", "I", "User", "URL", "Item", "Items", "A", "B2", "_", "Ö", "x", "y",
        ]);
        let name = prop::collection::vec(word, 1..6).prop_map(|words| words.concat());
        prop::collection::btree_set(name, MANY + 1..400)
            .prop_map(|names| names.into_iter().collect())
    }

    proptest! {
        #[test]
        fn groups_are_never_too_large(names in names(), parts in any::<[bool; 7]>()) {
            let part = |at: usize| if parts[at % 7] { Part::Functions } else { Part::Fields };
            let members: Vec<Member> =
                names.iter().enumerate().map(|(at, name)| member(part(at), name)).collect();
            let rules = rules(&members);
            let sorted = Sorted::new(&rules, &members);
            // Different names can be the same words, but not many of them here.
            prop_assert!(sorted.largest() <= MANY + 10, "{:?}", rules);
            prop_assert!(sorted.groups.iter().all(|group| !group.is_empty()), "{:?}", rules);
            let placed: usize = sorted.groups.iter().map(Vec::len).sum();
            prop_assert_eq!(placed + sorted.loose, names.len());
        }

        #[test]
        fn rules_survive_in_keys(names in names()) {
            let members: Vec<Member> =
                names.iter().map(|name| member(Part::Fields, name)).collect();
            for rule in rules(&members) {
                let mut key: SymbolKey = "csharp:`Shop.Core`:Order#+1".parse().unwrap();
                key.path.push(Descriptor { kind: DescKind::Group, name: rule.text() });
                prop_assert_eq!(Rule::of_key(&key.to_string()), Some(rule));
            }
        }
    }
}
