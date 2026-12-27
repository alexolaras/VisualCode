//! Real repositories at fixed commits, prepared as their developers would have them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};
use plat_engine::Folder;
use plat_langs::{VueMapper, roslyn_program, typescript_program};
use plat_model::LangId;

use crate::tools::{self, dotnet, dotnet_tool, name_and_version, node_modules, run};

pub struct Repo {
    pub name: &'static str,
    pub lang: LangId,
    url: &'static str,
    commit: &'static str,
    /// Workspace packages that import each other by name. An install would link
    /// them into `node_modules`; we do only that part of it.
    linked: Option<Linked>,
    /// The release of Vue it uses, if it has Vue components.
    vue: Option<&'static str>,
}

struct Linked {
    scope: &'static str,
    packages: &'static str,
}

pub static REPOS: [Repo; 5] = [
    Repo {
        name: "ripgrep",
        lang: LangId::Rust,
        url: "https://github.com/BurntSushi/ripgrep",
        commit: "4649aa9700619f94cf9c66876e9549d83420e16c",
        linked: None,
        vue: None,
    },
    Repo {
        name: "excalidraw",
        lang: LangId::TypeScript,
        url: "https://github.com/excalidraw/excalidraw",
        commit: "c2afe49b0c37eef1983e65fc6a4a15d873a1fd0c",
        linked: Some(Linked { scope: "@excalidraw", packages: "packages" }),
        vue: None,
    },
    Repo {
        name: "element-plus",
        lang: LangId::TypeScript,
        url: "https://github.com/element-plus/element-plus",
        commit: "2d4feb2952e68bc07a2a109fdda0ab3f2ff47b07",
        linked: Some(Linked { scope: "@element-plus", packages: "packages" }),
        vue: Some("vue@3.5.48"),
    },
    Repo {
        name: "jellyfin",
        lang: LangId::CSharp,
        url: "https://github.com/jellyfin/jellyfin",
        // Release 10.11.11, which builds with .NET 9.
        commit: "1fbd8739292cce610231be93daf43368733edf63",
        linked: None,
        vue: None,
    },
    Repo {
        name: "kavita",
        lang: LangId::CSharp,
        url: "https://github.com/Kareadita/Kavita",
        // Release 0.9.2.
        commit: "4eac603f61e17a9813dd26f0b5bdd5f519a1bd52",
        linked: None,
        vue: None,
    },
];

impl Repo {
    pub fn path(&self) -> PathBuf {
        tools::corpus().join("repos").join(self.name)
    }

    pub fn server(&self) -> Result<PathBuf> {
        match self.lang {
            LangId::Rust => tools::rust_analyzer(),
            LangId::TypeScript => {
                Ok(typescript_program(&tools::servers()?.join("node_modules")).into())
            }
            LangId::Python => bail!("no Python repository yet"),
            LangId::CSharp => Ok(roslyn_program(&tools::servers()?.join("roslyn")).into()),
        }
    }

    pub fn vue_mapper(&self) -> Result<Option<VueMapper>> {
        self.vue.map(|_| Ok(VueMapper::new(tools::servers()?.join("node_modules")))).transpose()
    }

    /// The SCIP index: where an independent run says each reference leads. `None` for Vue, which
    /// no indexer can read.
    pub fn index(&self) -> Option<PathBuf> {
        let indexer = match self.lang {
            _ if self.vue.is_some() => return None,
            LangId::Rust => std::env::var("RUSTUP_TOOLCHAIN").unwrap_or_default(),
            LangId::TypeScript => name_and_version(tools::SCIP_TYPESCRIPT).1.into(),
            LangId::Python => return None,
            LangId::CSharp => name_and_version(tools::SCIP_DOTNET).1.into(),
        };
        Some(self.answers(&indexer).with_added_extension("scip"))
    }

    /// Where to keep the answers of another tool.
    ///
    /// The name contains the version of everything that has a say in them. An
    /// upgrade then asks again instead of comparing with old answers.
    pub fn answers(&self, tool: &str) -> PathBuf {
        let name = format!("{}-{}-{tool}", self.name, &self.commit[..7]);
        tools::corpus().join("scip").join(name)
    }
}

/// The repositories with these names, or all of them if there are no names.
pub fn select(names: &[&str]) -> Result<Vec<&'static Repo>> {
    if let Some(unknown) = names.iter().find(|name| REPOS.iter().all(|repo| repo.name != **name)) {
        bail!("there is no test repository called {unknown}");
    }
    let wanted = |repo: &&Repo| names.is_empty() || names.contains(&repo.name);
    Ok(REPOS.iter().filter(wanted).collect())
}

/// Downloads and indexes a repository. Does nothing if that was done before.
pub fn prepare(repo: &Repo) -> Result<()> {
    check_out(repo).with_context(|| format!("cannot check out {}", repo.name))?;
    let modules = repo.path().join("node_modules");
    if let Some(linked) = &repo.linked {
        link_packages(&repo.path().join(linked.packages), &modules.join(linked.scope))?;
    }
    if let Some(vue) = repo.vue {
        for packages in [&[vue][..], &tools::VUE_TOOLS] {
            tools::install_npm(packages)?;
        }
        link_directory(&node_modules(vue).join("vue"), &modules.join("vue"))?;
    }
    match repo.lang {
        LangId::Rust | LangId::Python => {}
        LangId::TypeScript => {
            tools::servers()?;
            tools::install_npm(&[tools::SCIP_TYPESCRIPT])?;
        }
        LangId::CSharp => {
            tools::servers()?;
            tools::install_dotnet_tool(tools::SCIP_DOTNET)?;
            restore(repo)?;
        }
    }
    index(repo).with_context(|| format!("cannot index {}", repo.name))
}

/// Installs the packages of all C# projects, also of those that are not part of the solution.
fn restore(repo: &Repo) -> Result<()> {
    let restore = |what: &Path| {
        // Known holes in packages are not what we are here to check.
        let options = ["--verbosity=quiet", "-p:NuGetAudit=false"];
        run(dotnet().arg("restore").arg(what).args(options).current_dir(repo.path()))
    };
    restore(&repo.path())?;
    let folder = Folder::read(&repo.path(), &[])?;
    for project in folder.projects.keys() {
        let project = repo.path().join(project.as_str());
        if !project.with_file_name("obj").join("project.assets.json").exists() {
            restore(&project)?;
        }
    }
    Ok(())
}

fn check_out(repo: &Repo) -> Result<()> {
    let path = repo.path();
    let git = || {
        let mut git = Command::new("git");
        // The same bytes on every platform, whatever the user's settings are.
        git.args(["-c", "core.autocrlf=false", "-c", "core.longpaths=true", "-C"]).arg(&path);
        git
    };
    if path.join(".git").exists() {
        let head = git().args(["rev-parse", "HEAD"]).output()?;
        if head.stdout.trim_ascii() == repo.commit.as_bytes() {
            return Ok(());
        }
    }
    println!("{}: downloading {}", repo.name, repo.url);
    fs::create_dir_all(&path)?;
    run(git().args(["init", "--quiet"]))?;
    run(git().args(["fetch", "--quiet", "--depth=1", repo.url, repo.commit]))?;
    run(git().args(["checkout", "--quiet", "--force", "--detach", "FETCH_HEAD"]))
}

fn link_packages(from: &Path, into: &Path) -> Result<()> {
    for package in fs::read_dir(from)? {
        let package = package?;
        if package.path().join("package.json").exists() {
            link_directory(&package.path(), &into.join(package.file_name()))?;
        }
    }
    Ok(())
}

fn link_directory(target: &Path, link: &Path) -> Result<()> {
    if link.exists() {
        return Ok(());
    }
    fs::create_dir_all(link.parent().context("a link has a parent")?)?;
    make_link(target, link)
}

#[cfg(windows)]
fn make_link(target: &Path, link: &Path) -> Result<()> {
    // Junctions, unlike symbolic links, need no special rights.
    let mut command = Command::new("cmd");
    command.args(["/C", "mklink", "/J"]).arg(link).arg(dunce::canonicalize(target)?);
    run(&mut command)
}

#[cfg(unix)]
fn make_link(target: &Path, link: &Path) -> Result<()> {
    Ok(std::os::unix::fs::symlink(fs::canonicalize(target)?, link)?)
}

fn index(repo: &Repo) -> Result<()> {
    let Some(output) = repo.index().filter(|output| !output.exists()) else {
        return Ok(());
    };
    println!("{}: indexing", repo.name);
    fs::create_dir_all(output.parent().context("the path has a parent")?)?;
    let mut command = match repo.lang {
        LangId::Rust => {
            // Without this, one network hiccup is enough for rust-analyzer to leave out
            // every dependency, index the rest, and report success.
            run(Command::new("cargo").args(["fetch", "--quiet"]).current_dir(repo.path()))?;
            let server = tools::rust_analyzer()?;
            let config = output.with_added_extension("json");
            let options = plat_langs::server(repo.lang, server.clone()).settings.options;
            fs::write(&config, options.to_string())?;
            let mut command = Command::new(server);
            command.arg("scip").arg(repo.path()).arg("--config-path").arg(config);
            command
        }
        LangId::TypeScript => {
            let script = "@sourcegraph/scip-typescript/dist/src/main.js";
            let mut command = Command::new("node");
            command.arg(node_modules(tools::SCIP_TYPESCRIPT).join(script));
            command.args(["index", "--no-progress-bar", "--cwd"]).arg(repo.path());
            command
        }
        LangId::Python => bail!("scip-python does not start on Windows"),
        LangId::CSharp => {
            let mut command = Command::new(dotnet_tool(tools::SCIP_DOTNET));
            command.args(["index", "--skip-dotnet-restore"]).current_dir(repo.path());
            command
        }
    };
    run(command.arg("--output").arg(output))
}
