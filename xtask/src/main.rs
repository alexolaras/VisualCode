//! Developer tasks. Run with `cargo xtask <task>`.

mod accuracy;
mod answer_key;
mod corpus;
mod frames;
mod live;
mod tools;

use std::process::ExitCode;

const USAGE: &str = "\
usage: cargo xtask <task>

  servers             install the language servers that the window brings along
  corpus [NAME...]    download the test repositories and tools into .corpus/
  accuracy [NAME...]  compare resolved references with what other tools say about the same code
  live [NAME...]      change files of a test repository, and check that the map follows
  frames              open the window and measure how evenly it draws
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["servers"] => tools::servers().map(drop),
        ["corpus", ref names @ ..] => {
            corpus::select(names).and_then(|repos| repos.into_iter().try_for_each(corpus::prepare))
        }
        ["accuracy", ref names @ ..] => accuracy::run(names),
        ["live", ref names @ ..] => live::run(names),
        ["frames"] => frames::run(),
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
