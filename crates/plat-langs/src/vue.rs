use std::fs;

use camino::{Utf8Path, Utf8PathBuf};
use plat_lsp::ServerSpec;
use serde_json::json;

/// Lets TypeScript's server read Vue components.
///
/// TypeScript 7.1 reads files it does not know through "content mappers", programs that turn a
/// file into TypeScript and say which part came from where. Vue provides one. Most projects do
/// not have it yet, so we bring our own.
#[derive(Clone, Debug)]
pub struct VueMapper {
    /// A `node_modules` folder with `@vue/content-mapper` and TypeScript 7.1 in it.
    packages: Utf8PathBuf,
}

impl VueMapper {
    pub fn new(packages: Utf8PathBuf) -> Self {
        VueMapper { packages }
    }

    /// Its own description of itself, which says what version it is.
    pub fn version(&self) -> Option<String> {
        fs::read_to_string(self.packages.join("@vue/content-mapper/package.json")).ok()
    }

    /// Only for workspaces the user has trusted, like the server itself.
    pub fn add_to(&self, spec: &mut ServerSpec) {
        // The mapper looks for TypeScript 7.1 in the project, and then here.
        spec.env.push(("NODE_PATH", self.packages.clone().into()));
        let settings = &mut spec.settings;
        settings.options["runExternalCode"] = true.into();
        // The server refuses mappers from folders it was not told about.
        settings.folders.push(self.packages.clone());
        // For components that belong to no `tsconfig.json`, as in projects without TypeScript.
        let manifest = json!({
            "name": "@vue/content-mapper",
            "exec": ["node", format!("{}/start.js", self.mapper())],
            "dynamicConfig": true,
            "extensions": [".vue"],
        });
        let mapper = json!({
            "contributorId": "plat",
            "extensions": [".vue"],
            "inferredProjectContribution": { "manifest": manifest },
        });
        settings.setup.push((
            "custom/setContentMapperContributions",
            json!({ "contributions": [mapper], "openDocuments": [] }),
        ));
    }

    /// A `tsconfig.json` with the mapper added, for the server's eyes only: the file on disk
    /// stays as it is. `None` if the project brings a mapper itself.
    pub fn configure(&self, config: &str) -> Option<String> {
        if config.contains("\"contentMappers\"") {
            return None;
        }
        let (before, after) = config.split_at(opening_brace(config)? + 1);
        let mappers = json!([{ "package": self.mapper() }]);
        Some(format!("{before} \"contentMappers\": {mappers},{after}"))
    }

    fn mapper(&self) -> String {
        self.packages.join("@vue/content-mapper").as_str().replace('\\', "/")
    }
}

/// Whether a file tells TypeScript how to compile.
pub fn is_tsconfig(path: &str) -> bool {
    let name = Utf8Path::new(path).file_name().unwrap_or_default();
    (name.starts_with("tsconfig") || name.starts_with("jsconfig")) && name.ends_with(".json")
}

/// Where the outermost object starts. These files may have comments in front of it.
fn opening_brace(config: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        let rest = &config[at..];
        at += match rest.trim_start_matches('\u{feff}').trim_start() {
            text if text.starts_with("//") => rest.find("//")? + text.find('\n')? + 1,
            text if text.starts_with("/*") => rest.find("/*")? + text.find("*/")? + 2,
            text if text.starts_with('{') => return Some(at + rest.find('{')?),
            _ => return None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_itself_to_any_config() {
        let mapper = VueMapper::new("/tools/node_modules".into());
        let entry = r#""contentMappers": [{"package":"/tools/node_modules/@vue/content-mapper"}],"#;
        for (before, after) in [
            ("{", "}"),
            ("{", "\n  // All of it.\n  \"include\": [\"src\"],\n}\n"),
            ("\u{feff}/* { */\n// { \"a\": 1 }\n\n{", " \"extends\": \"./base.json\" }"),
        ] {
            let expected = format!("{before} {entry}{after}");
            assert_eq!(mapper.configure(&format!("{before}{after}")), Some(expected));
        }
        assert_eq!(mapper.configure(r#"{ "contentMappers": [] }"#), None);
        assert_eq!(mapper.configure("// only a comment"), None);
        assert_eq!(mapper.configure(""), None);
    }

    #[test]
    fn knows_a_config_by_its_name() {
        assert!(is_tsconfig("tsconfig.json") && is_tsconfig("app/tsconfig.app.json"));
        assert!(is_tsconfig("web/jsconfig.json"));
        assert!(!is_tsconfig("package.json") && !is_tsconfig("tsconfig.json/a.ts"));
    }
}
