//! `kepler <command>`. Run it without a command for the list.

mod hub;
mod seat;
mod show;

use std::process::ExitCode;

const USAGE: &str = "usage: kepler <command>

  hub      lets several agents work on one game";

fn main() -> ExitCode {
    let mut args = lexopt::Parser::from_env();
    match args.next() {
        Ok(Some(lexopt::Arg::Value(command))) if command == "hub" => hub::run(args),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(hub::USED_WRONG)
        }
    }
}
