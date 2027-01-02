//! `cargo xtask <command>`. Run it without a command for the list.

mod agents;
mod anim;
mod baselines;
mod benches;
mod changes;
mod coverage;
mod deny;
mod docs;
mod frames;
mod fuzz;
mod gate;
mod gate_review;
mod genres;
mod gltf_samples;
mod hashes;
mod leftovers;
mod loosening;
mod machine;
mod main_green;
mod miri;
mod mutants;
mod pipeline;
mod planted;
mod ratchet;
mod review;
mod rules;
mod run;
mod sanitizers;
mod sleeps;
mod soak;
mod tidy;
mod timings;
mod tools;
mod unsafes;
mod update;
mod web;

use std::process::ExitCode;

/// A message for the person who runs this.
type Result<T = ()> = std::result::Result<T, String>;

const USAGE: &str = "usage: cargo xtask <command>

  gate                 every PR gate
      --part <part>    only checks, tests, fuzz, benches, frames or mutants. CI runs them at the
                       same time
  rules                only the rules that need no build. With KEPLER_PR_NUMBER, also the
                       review record of that PR
  reviews              the review record of each merged PR, and the sums, for a retrospective
      --since <day>    only PRs merged since then, such as 2026-12-29
  coverage             runs the tests with coverage, against `gates/baselines/`
      --like-ci        without a graphics card or a sound card, as CI measures it. Run it before
                       a push
  benches              counts the instructions of the benchmarks of `crates/sim`, against `main`
  soak                 30 minutes of the test game, then of a project, over a simulated network, in a
                       build for speed: no leak, and no more allocations or packets per tick at the end
  frames               times each case of the render samples against `main`, built here too, and
                       fails at 1.5 times as long, or 1.1 on average. Without a graphics card,
                       Mesa's lavapipe draws
  licenses             licenses and sources of all dependencies, known problems of new ones
  advisories           known problems of all dependencies, for the nightly run
  miri                 unit tests of the crates with `unsafe` for miri, for the nightly run.
                       First a bug on purpose
  sanitizers           tests of Jolt and wasmtime with AddressSanitizer and LeakSanitizer, for
                       the nightly run. First a bug on purpose
  hash-compare         state hashes of the fixed scenes: native, wasm32 and golden
      --native         without wasm32
      --release        with a release build
  web                  lints and builds the web page of the player, and compares its state with native
  mutants              mutates the changed lines of `crates/sim`: a test must catch each
      --part <part>    a seventh of all mutants: 0 to 6, or `today` for the nightly run
  fuzz                 fuzzes the decoders of snapshots, replays, messages and UGAS documents
      --seconds <n>    for this long, instead of 30 s
      --run <target> <file>...
                       runs a fuzz target once on each input, to see a finding again
      --clean          removes the fuzz builds of our own crates, for the cache of CI
  timings              measures builds against the budgets, after a gate
  gltf-samples         fetches the Khronos glTF sample models of crates/present/anim/samples.toml
                       into target/, and checks what kepler-anim reads from each
      --write          writes crates/present/anim/tests/samples.txt anew instead
  room                 says whether one more worker fits on this machine
  tidy                 removes the checkouts of agents whose PR is merged
      --dry-run        only says what it would do
  update <pr|branch>   merges `main` into it and what it needs, settles Cargo.lock, runs rustfmt and
                       Clippy of the crates the merge changed, and pushes
      --coverage       runs the merge's `coverage --like-ci` before the push too
  docs                 checks the guide in `docs/guide/`, builds the rustdoc of the public crates
                       and packs `kepler-docs-<version>.tar.gz` into the build folder's `docs/`
      --extend-css <file>
                       with this stylesheet in rustdoc, such as docs/guide/rustdoc.css
      --check          only checks the guide, as `rules` does
      --versions <file>
                       prints `versions.json` from the releases that
                       `gh api --paginate repos/<repo>/releases` gave. For CI, see
                       .github/workflows/release.yml
  golden               writes new golden hashes. Say in the PR why they changed
  tools                downloads the C++ compiler for wasm32
      --mutants        also installs cargo-mutants
  anim [project]       how far each marker of each clip of each model of a project misses, such
                       as a planted foot that slides, and fails if one is over its limit. The
                       project is games/arena if none is named
  loosening <pr> [sha] sets the status `loosening` of a PR: does a gate get looser without
                       `gate-review`? With a sha, only if that is still the PR's head. For CI, see
                       .github/workflows/loosening.yml
  ratchet              after a merge, opens a PR with the baselines that got stricter, for CI
  main-green           sets the status `main-green` on every open PR: is the newest run on `main`
                       green, or is the PR's last commit a `fix-forward`? For CI
  agents               the dispatcher of decision 0009: starts agents from the labels of issues and
                       PRs, reports those that stopped, and tells them when `main` moves. Runs
                       until `main` changes it. See agents/kepler-agents.service
      --once           one pass
  pipeline sync        merges `main` into each open PR that is behind, or labels it `needs-merge`
  pipeline gate <run> <sha>
                       labels the PRs with this head `needs-fix` if the CI run failed `gate`
  pipeline review      labels each open PR without a review record `needs-review`. For CI, see
                       .github/workflows/pipeline.yml";

fn main() -> ExitCode {
    if let Some(code) = coverage::wrap_rustc() {
        return code;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // Before going to the root, for a path that the person gives.
    let here = std::env::current_dir().ok();
    let result = run::go_to_root().and_then(|()| match args[..] {
        ["gate"] => machine::with_slot(gate::all),
        ["gate", "--part", part] => {
            gate::Part::parse(part).and_then(|part| machine::with_slot(|| gate::part(part)))
        }
        ["rules"] => rules::check(),
        ["coverage"] => machine::with_slot(coverage::tests),
        ["coverage", "--like-ci"] => machine::with_slot(coverage::tests_like_ci),
        ["reviews"] => review::count(None),
        ["reviews", "--since", day] => review::count(Some(day)),
        ["benches"] => machine::with_slot(benches::check),
        ["frames"] => machine::with_slot(frames::check),
        ["soak"] => machine::with_slot(soak::check),
        ["licenses"] => deny::check(),
        ["advisories"] => deny::advisories(),
        ["miri"] => machine::with_slot(miri::run),
        ["sanitizers"] => machine::with_slot(sanitizers::run),
        ["hash-compare", ref flags @ ..] => hashes::Options::parse(flags)
            .and_then(|options| machine::with_slot(|| hashes::compare(options))),
        ["web"] => machine::with_slot(|| web::lints().and_then(|()| web::check())),
        ["mutants"] => machine::with_slot(mutants::check),
        ["mutants", "--part", part] => machine::with_slot(|| mutants::check_part(part)),
        ["fuzz"] => machine::with_slot(fuzz::check),
        ["fuzz", "--seconds", seconds] => {
            fuzz::seconds(seconds).and_then(|seconds| machine::with_slot(|| fuzz::run(seconds)))
        }
        ["fuzz", "--run", target, ref files @ ..] if !files.is_empty() => {
            machine::with_slot(|| fuzz::inputs(target, files, here.as_deref()))
        }
        ["fuzz", "--clean"] => fuzz::clean(),
        ["timings"] => machine::with_slot(timings::report),
        ["gltf-samples"] => machine::with_slot(gltf_samples::check),
        ["gltf-samples", "--write"] => machine::with_slot(|| gltf_samples::run(true)),
        ["room"] => machine::room(),
        ["tidy"] => tidy::run(false),
        ["tidy", "--dry-run"] => tidy::run(true),
        ["update", target] => update::run(target, false),
        ["update", "--coverage", target] => update::run(target, true),
        ["docs"] => machine::with_slot(|| docs::bundle(None)),
        ["docs", "--extend-css", css] => {
            let css = here
                .as_deref()
                .map_or_else(|| css.into(), |here| here.join(css));
            machine::with_slot(|| docs::bundle(Some(css)))
        }
        ["docs", "--check"] => docs::check_only(),
        ["docs", "--versions", file] => docs::versions(
            &here
                .as_deref()
                .map_or_else(|| file.into(), |here| here.join(file)),
        ),
        ["golden"] => hashes::write_golden(),
        ["tools"] => tools::wasi_sdk().map(|path| println!("{}", path.display())),
        ["tools", "--mutants"] => tools::wasi_sdk().and(mutants::program()).map(|_| ()),
        ["ratchet"] => ratchet::run(),
        ["loosening", pr] => gate_review::run(pr, None),
        ["loosening", pr, sha] => gate_review::run(pr, Some(sha)),
        ["main-green"] => main_green::run(),
        ["agents"] => agents::run(false),
        ["agents", "--once"] => agents::run(true),
        ["pipeline", "sync"] => pipeline::sync(),
        ["pipeline", "gate", run, sha] => pipeline::gate(run, sha),
        ["pipeline", "review"] => pipeline::review(),
        ["anim"] => anim::run(None, None),
        ["anim", project] => anim::run(Some(project), here.as_deref()),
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
