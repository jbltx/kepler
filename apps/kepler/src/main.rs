//! `kepler <command>`. Run it without a command for the list.

mod block;
mod games;
mod hub;
mod mcp;
mod play;
mod player;
mod replay;
mod seat;
mod show;
mod workspace;

use std::process::ExitCode;

const USAGE: &str = "usage: kepler <command>

  block    adds reusable parts to a game, and updates them
  hub      lets several agents work on one game
  mcp      gives an agent the hub as tools, over the Model Context Protocol
  play     runs a script on a scene or on arena, and records a replay
  replay   checks a recorded run, branches it, compares two, or explains a value";

fn main() -> ExitCode {
    let mut args = lexopt::Parser::from_env();
    match args.next() {
        Ok(Some(lexopt::Arg::Value(command))) if command == "block" => block::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "hub" => hub::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "mcp" => mcp::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "play" => play::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "replay" => replay::run(args),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(hub::USED_WRONG)
        }
    }
}
