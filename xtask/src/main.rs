//! `cargo xtask <command>`. Run it without a command for the list.

mod baselines;
mod changes;
mod coverage;
mod deny;
mod gate;
mod hashes;
mod leftovers;
mod loosening;
mod machine;
mod mutants;
mod review;
mod rules;
mod run;
mod sleeps;
mod tidy;
mod timings;
mod tools;
mod train;
mod update;
mod web;

use std::process::ExitCode;

/// A message for the person who runs this.
type Result<T = ()> = std::result::Result<T, String>;

const USAGE: &str = "usage: cargo xtask <command>

  gate                 every PR gate
      --part <part>    only checks, tests or mutants. CI runs them at the same time
      --no-mutants     without the last part, for the train
  rules                only the rules that need no build
  licenses             licenses and sources of all dependencies, known problems of new ones
  advisories           known problems of all dependencies, for the nightly run
  hash-compare         state hashes of the fixed scenes: native, wasm32 and golden
      --native         without wasm32
      --release        with a release build
  web                  lints and builds the web page of the player, and compares its state with native
  mutants              mutates the changed lines of `crates/sim`: a test must catch each
      --part <part>    a seventh of all mutants: 0 to 6, or `today` for the nightly run
  timings              measures builds against the budgets, after a gate
  room                 says whether one more worker fits on this machine
  tidy                 removes the checkouts of agents whose PR is merged
      --dry-run        only says what it would do
  update <pr|branch>   merges `main` into it and what it needs, settles Cargo.lock, and pushes
  golden               writes new golden hashes. The PR needs the `gate-change` label
  tools                downloads the C++ compiler for wasm32
      --mutants        also installs cargo-mutants
  train                merges the PRs that are ready
      --dry-run        only says what it would do, after running the gates
      --pick <bundle>  first job: merges the PRs into one commit
      --test <bundle>  second job: runs the gates on that commit
      --land <bundle>  third job: puts that commit on `main`, or refuses a PR";

fn main() -> ExitCode {
    if let Some(code) = coverage::wrap_rustc() {
        return code;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = run::go_to_root().and_then(|()| match args[..] {
        ["gate"] => machine::with_slot(gate::all),
        ["gate", "--no-mutants"] => machine::with_slot(gate::without_mutants),
        ["gate", "--part", part] => {
            gate::Part::parse(part).and_then(|part| machine::with_slot(|| gate::part(part)))
        }
        ["rules"] => rules::check(),
        ["licenses"] => deny::check(),
        ["advisories"] => deny::advisories(),
        ["hash-compare", ref flags @ ..] => hashes::Options::parse(flags)
            .and_then(|options| machine::with_slot(|| hashes::compare(options))),
        ["web"] => machine::with_slot(|| web::lints().and_then(|()| web::check())),
        ["mutants"] => machine::with_slot(mutants::check),
        ["mutants", "--part", part] => machine::with_slot(|| mutants::check_part(part)),
        ["timings"] => machine::with_slot(timings::report),
        ["room"] => machine::room(),
        ["tidy"] => tidy::run(false),
        ["tidy", "--dry-run"] => tidy::run(true),
        ["update", target] => update::run(target),
        ["golden"] => hashes::write_golden(),
        ["tools"] => tools::wasi_sdk().map(|path| println!("{}", path.display())),
        ["tools", "--mutants"] => tools::wasi_sdk().and(mutants::program()).map(|_| ()),
        ["train", "--dry-run"] => train::dry_run(),
        ["train", "--pick", bundle] => train::pick(bundle),
        ["train", "--test", bundle] => train::test(bundle),
        ["train", "--land", bundle] => train::land(bundle),
        _ => Err(USAGE.into()),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
