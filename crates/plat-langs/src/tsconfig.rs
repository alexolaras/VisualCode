use camino::Utf8Path;
use serde_json::Value;

/// What TypeScript's server looks for in the folders above a file.
pub const TSCONFIGS: [&str; 2] = ["tsconfig.json", "jsconfig.json"];

/// Whether a file tells TypeScript how to compile.
pub fn is_tsconfig(path: &str) -> bool {
    let name = Utf8Path::new(path).file_name().unwrap_or_default();
    (name.starts_with("tsconfig") || name.starts_with("jsconfig")) && name.ends_with(".json")
}

/// Whether a `tsconfig.json` may ask for the rules that Node.js has for modules, such as with
/// `"module": "nodenext"` or by building on `@tsconfig/node22`.
pub fn is_for_node(config: &str) -> bool {
    let config = config.to_ascii_lowercase();
    ["node16", "node18", "node2", "nodenext"].iter().any(|name| config.contains(name))
}

/// A `tsconfig.json` that refers to these projects as well, given by the absolute paths of theirs.
/// `None` if it makes no sense.
///
/// If a file is in several of these projects, TypeScript takes the last one. So those that were
/// there before come after them.
pub fn with_references(config: &str, projects: &[String]) -> Option<String> {
    let entries: Vec<String> =
        projects.iter().map(|path| serde_json::json!({ "path": path }).to_string()).collect();
    let entries = entries.join(",");
    let Some(at) = value_of(config, "references") else {
        return with(config, "references", &format!("[{entries}]"));
    };
    let (before, after) = config.split_at(at);
    Some(format!("{before}[{entries},{}", after.strip_prefix('[')?))
}

/// Adds a member to the outermost object. `None` if there is no object.
pub(crate) fn with(config: &str, key: &str, value: &str) -> Option<String> {
    let start = Tokens { text: config, at: 0 }.find(|(_, token)| *token == "{")?.0;
    let (before, after) = config.split_at(start + 1);
    Some(format!("{before} {}: {value},{after}", Value::from(key)))
}

/// Where the value of a member of the outermost object starts.
pub(crate) fn value_of(config: &str, key: &str) -> Option<usize> {
    let mut depth = 0;
    let mut tokens = Tokens { text: config, at: 0 };
    let key = Value::from(key).to_string();
    while let Some((_, token)) = tokens.next() {
        match token {
            "{" | "[" => depth += 1,
            "}" | "]" => depth -= 1,
            // The same text can also be a value.
            _ if depth == 1 && token == key && tokens.next()?.1 == ":" => {
                return Some(tokens.next()?.0);
            }
            _ => {}
        }
    }
    None
}

/// The parts of a JSON file that may have comments, each with its position: strings with their quotes,
/// and every other character on its own.
struct Tokens<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Iterator for Tokens<'a> {
    type Item = (usize, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let rest = &self.text[self.at..];
            let first = rest.chars().next()?;
            let past = |end: &str| rest[2..].find(end).map_or(rest.len(), |at| 2 + at + end.len());
            let (length, is_token) = match first {
                '/' if rest.starts_with("//") => (past("\n"), false),
                '/' if rest.starts_with("/*") => (past("*/"), false),
                '"' => {
                    let mut is_escaped = false;
                    let end = rest[1..].find(|c| {
                        let is_end = c == '"' && !is_escaped;
                        is_escaped = c == '\\' && !is_escaped;
                        is_end
                    });
                    (end.map_or(rest.len(), |end| end + 2), true)
                }
                _ => (first.len_utf8(), !first.is_whitespace() && first != '\u{feff}'),
            };
            let start = self.at;
            self.at += length;
            if is_token {
                return Some((start, &rest[..length]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_config_by_its_name() {
        assert!(is_tsconfig("tsconfig.json") && is_tsconfig("app/tsconfig.app.json"));
        assert!(is_tsconfig("web/jsconfig.json"));
        assert!(!is_tsconfig("package.json") && !is_tsconfig("tsconfig.json/a.ts"));
    }

    #[test]
    fn adds_members_to_any_config() {
        for (before, after) in [
            ("{", "}"),
            ("{", "\n  // All of it.\n  \"include\": [\"src\"],\n}\n"),
            ("\u{feff}/* { */\n// { \"a\": 1 }\n\n{", " \"extends\": \"./base.json\" }"),
        ] {
            let expected = format!("{before} \"files\": [],{after}");
            assert_eq!(with(&format!("{before}{after}"), "files", "[]"), Some(expected));
        }
        assert_eq!(with("// only a comment", "files", "[]"), None);
        assert_eq!(with("", "files", "[]"), None);
    }

    #[test]
    fn projects_come_before_those_that_were_there() {
        let shop = r#"{"path":"/shop"}"#;
        let cases = [
            ("{}", format!(r#"{{ "references": [{shop}],}}"#)),
            (r#"{ "references": [] }"#, format!(r#"{{ "references": [{shop},] }}"#)),
            (
                r#"{ "references" : /* All. */ [{ "path": "./a" }] }"#,
                format!(r#"{{ "references" : /* All. */ [{shop},{{ "path": "./a" }}] }}"#),
            ),
            // None of these are the references.
            (
                r#"{ "a\"": { "references": [] }, "name": "references", // "references": []
                     "files": [] }"#,
                format!(
                    r#"{{ "references": [{shop}], "a\"": {{ "references": [] }}, "name": "references", // "references": []
                     "files": [] }}"#
                ),
            ),
        ];
        for (config, expected) in cases {
            assert_eq!(with_references(config, &["/shop".into()]), Some(expected), "{config}");
        }
        assert_eq!(with_references(r#"{ "references": null }"#, &["/shop".into()]), None);
        assert_eq!(with_references("", &["/shop".into()]), None);
    }
}
