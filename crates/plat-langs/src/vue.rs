use std::fs;

use camino::Utf8PathBuf;
use plat_lsp::ServerSpec;
use serde_json::json;

use crate::tsconfig::{value_of, with};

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
        if value_of(config, "contentMappers").is_some() {
            return None;
        }
        with(config, "contentMappers", &json!([{ "package": self.mapper() }]).to_string())
    }

    fn mapper(&self) -> String {
        self.packages.join("@vue/content-mapper").as_str().replace('\\', "/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_itself_to_a_config_unless_there_is_a_mapper() {
        let mapper = VueMapper::new("/tools/node_modules".into());
        let entry = r#""contentMappers": [{"package":"/tools/node_modules/@vue/content-mapper"}],"#;
        assert_eq!(mapper.configure("{}"), Some(format!("{{ {entry}}}")));
        assert_eq!(mapper.configure(r#"{ "contentMappers": [] }"#), None);
        assert_eq!(mapper.configure(""), None);
    }
}
