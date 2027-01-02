//! `kepler <command>`, as a library: the program `kepler` runs [`main`], and the server that
//! `kepler build` makes runs [`serve_native`].

mod audit;
mod block;
mod build;
mod games;
mod hub;
mod join;
mod lag;
mod live;
mod mcp;
mod package;
mod play;
mod player;
mod project;
mod relay;
mod replay;
mod seat;
mod serve;
mod show;
mod web;
mod workspace;

use std::process::ExitCode;

pub use serve::serve_native;

const USAGE: &str = "usage: kepler <command>

  audit    follows a value back to the edits, reasons and playtests behind it
  block    adds reusable parts to a game, and updates them
  build    makes the package of a project for a platform: its player and its server, with its
           blocks' code linked to the engine, or its files for the web player
  hub      lets several agents work on one game
  mcp      gives an agent the hub as tools, over the Model Context Protocol
  play     runs a script on a scene or on a project, and records a replay. With --join, an
           agent plays a run of serve-game
  relay    forwards packets between peers that can't reach each other
  replay   checks a recorded run, branches it, compares two, or explains a value
  retro    counts conflicts, refused calls, edits taken back, failed playtests and waiting
  serve-game
           runs a project for players on other programs and devices, over WebTransport";

/// Runs the command of the command line, as the program `kepler` does.
pub fn main() -> ExitCode {
    let mut args = lexopt::Parser::from_env();
    match args.next() {
        Ok(Some(lexopt::Arg::Value(command))) if command == "audit" => audit::run_audit(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "block" => block::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "build" => build::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "hub" => hub::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "mcp" => mcp::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "play" => play::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "relay" => relay::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "replay" => replay::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "serve-game" => serve::run(args),
        Ok(Some(lexopt::Arg::Value(command))) if command == "retro" => audit::run_retro(args),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(hub::USED_WRONG)
        }
    }
}
