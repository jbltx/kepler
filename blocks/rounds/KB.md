# Rounds

The block brings two systems. `Rounds` plays rounds between teams of units:

- A unit whose `Health` reaches 0 goes down. It gets `KnockedOutEffect`, and so `State.Dead`, leaves every region it is in and enters none while it is down. It loses a life.
- While it has lives left, it stands up again after `StandUpDelay` seconds: it loses `KnockedOutEffect`, gets `StandUpEffect`, takes part in the regions again, and its body goes to its spawn, without linear velocity.
- A round ends once one team or none has a unit that stands, or will stand up again. That team wins: its units get `RoundWonEffect`. All others get `RoundLostEffect`. If no team is left, nobody wins.
- A unit whose `rounds_cue` is `[1]` tells its end of the round once, as a gameplay cue: `GameplayCue.Round.Won` if its team won, else `GameplayCue.Round.Lost`. A sound table of the game can play them.
- Once a round is over, nothing changes until a player sends `RoundsRestart`. Then the next round starts as the first one did: every unit stands, at its spawn, with `StandUpEffect` and the lives it first had.

`Match` is optional. It runs right after `Rounds`, and takes in the end of each round:

- With `rounds_match`, the rounds make a match. It counts the rounds that each team won. Once a team has won as many as `rounds_match` says, its units get `MatchWonEffect` and all others `MatchLostEffect`. The next round then starts a new match, from round 1 and from zero.
- With `rounds_pause`, the next round starts by itself that many ticks after the end of one, as if a player had sent `RoundsRestart`.

## Use it

1. Add the block, and put `rounds/Rounds` into `tick` of `project.toml`, after the systems that hurt or move units.
   Its crate, `systems/rounds`, is a member of the project's Cargo workspace, as for the chase block.
2. Give the controller of each unit the attribute set `RoundsAttributeSet`.
3. Give each unit a body in `bodies`, and write its team into `rounds_team`.
4. Optional: how often a unit can go down into `rounds_lives`, and where it stands up into `rounds_spawn`.
   To hear the end of a round, write `[1]` into `rounds_cue` of the units whose end the players should hear, such as the one a player drives.
5. Give the role of a player who may start the next round the set `Rounding`.
6. Optional: put `rounds/Match` into `tick` right after `rounds/Rounds`, and into `systems` of the block's entry. For a match, write how many won rounds win it into `rounds_match` of one entity, such as `[2]` for the best of three, and give each unit's controller the attribute set `RoundsMatchAttributeSet` too, so that a screen can show the score. To start the next round by itself, write the pause in ticks into `rounds_pause` of one entity, such as `[180]` for three seconds.
   `kepler block add`, and an update from a version without `Match`, put it at the end of `tick`. A game that wants neither a match nor a pause takes it out of `tick` and `systems` again, and keeps its state hashes.

## The parts

| Part | Who writes it | Holds |
|---|---|---|
| `rounds_team` | the game | `[team]`: any number. It makes the entity a unit of the round |
| `rounds_spawn` | the game | `[x, y, z]`: where its body stands up and starts each round. Without it, the body stays where it is |
| `rounds_cue` | the game | `[1]`: the unit tells its end of each round as a cue. `[0]` or none keeps it quiet |
| `rounds_match` | the game | `[wins]`, for `Match`: how many won rounds win a match. It reads the first entity that has it. Less than 1 counts as 1. Without it, there is no match |
| `rounds_pause` | the game | `[ticks]`, for `Match`: how long after the end of a round the next one starts by itself, up to an hour. It reads the first entity that has it. Less than 1 counts as 1. Without it, only `RoundsRestart` starts the next round |
| `rounds_lives` | the game, then the block | `[lives]`: how often it can still go down. Without it, once. The block takes one away at each knock-out |
| `rounds_start` | the block | `[lives]`: `rounds_lives` when the block first met the unit. Each round starts with it |
| `rounds_down` | the block | `[since, stands_at, handle]`: while the unit is down, the tick of the round it went down at, the one it stands up at or -1 if it stays down, and its instance of `KnockedOutEffect` or 0 |
| `rounds_result` | the block | `[handle]`: once the round is over, the unit's instance of `RoundWonEffect` or `RoundLostEffect`, or 0 |
| `rounds_match_result` | `Match` | `[handle]`: once the match is over, the unit's instance of `MatchWonEffect` or `MatchLostEffect`, or 0 |
| `rounds_clock` | the block | a resource: `[round, tick]`, the round from 1 and the ticks since it started |
| `rounds_outcome` | the block | a resource: `[1, team]` once `team` won, `[0]` once none did, `[]` while the round goes on. Any number can be a team |
| `rounds_score` | `Match` | a resource, with a match: `[team, wins, team, wins, …]`, the rounds that each team won in this match, in the order of the teams' numbers. `[]` before the first end of a round of a match |
| `rounds_counted` | `Match` | a resource: `[round, played]`, the last round of `rounds_clock` whose end it took in, and how many rounds of this match ended. `[]` before the first of a match |
| `rounds_shown` | `Match` | `[team, won, lost]`, with a match: the team and the counts that the unit's `RoundsWon` and `RoundsLost` show |
| `rounds_next` | `Match` | a resource, with a pause: `[tick]`, the tick of `rounds_clock` at which the next round starts by itself, while a round is over. `[]` otherwise |
| `RoundsWon`, `RoundsLost` | `Match` | attributes of `RoundsMatchAttributeSet`, with a match: the rounds of this match that the unit's team won, and those it didn't win. A unit that comes in or changes teams during a match shows its team's counts from the next tick on. A screen shows them as `own/RoundsWon` and `own/RoundsLost` |

## Change it

| What | Where |
|---|---|
| Health at the start | `Health` in `entities/rounds_attribute_set.yaml` |
| What a unit has when it stands up and at the start of a round | `StandUpEffect` in `entities/rounds_effects.yaml`: by default Health back to 100 |
| How long a unit stays down, in seconds, up to an hour | `StandUpDelay` in `entities/rounds_attribute_set.yaml`, or an effect on that attribute. At least one tick |
| What going down, winning or losing does | `KnockedOutEffect`, `RoundWonEffect` and `RoundLostEffect` in `entities/rounds_effects.yaml`: add modifiers, or more tags |
| What winning or losing a match does | `MatchWonEffect` and `MatchLostEffect` in `entities/rounds_match.yaml` |
| Which cue tells a won or a lost round | `RoundWonCueEffect` and `RoundLostCueEffect` in `entities/rounds_effects.yaml`. Keep them `Instant`: an instant effect tells its cue once |

## Good to know

- The block doesn't touch the body of a unit that goes down: the game shows it, by `State.Dead` or `rounds_down`. The chase, minds and perception blocks leave a unit with `State.Dead` alone.
- A round of only one team never ends.
- A unit with a `rounds_spawn` that stands up, or starts a round, gets its body at the spawn with a linear velocity of 0, but keeps its spin: the SDK can't set an angular velocity yet (#996). A body that spins can roll away from its spawn. The block doesn't touch the body of a unit without a `rounds_spawn`, not even its velocity.
- A unit that goes down in the tick the round ends, with lives left, counts as standing for its team. Once the round is over, nobody stands up until the next round.
- A `KnockedOutEffect` that a rule refuses leaves the unit down all the same, without `State.Dead`, and `handle` 0. The same holds for `RoundWonEffect` and `RoundLostEffect`: the round is over all the same.
- Keep `KnockedOutEffect`, `RoundWonEffect` and `RoundLostEffect` `Infinite`, without stacking, and let only the block remove them. The block removes each by its handle, and a handle that went already fails the system for that tick.
- The cue comes once per round end, in the tick the round ends. The outcome stays in the world, so a snapshot that is loaded again, or a tick that a client predicts again, doesn't end the round a second time. A presenter that runs a tick again sees the same cue event again, and hears it once if it drops an event it already had, as the player does.
- Each unit with `rounds_cue` tells its own end, from where it is. The block doesn't know who plays which unit. With a player on one side, as in a game against agents, give `rounds_cue` to that side's units, or only to the one the player drives, so that the player hears won or lost and never both. With players on two sides, every player hears both: to hear only one's own, a presenter would have to keep the cues of the units of others quiet, and the block can't do that.
- `RoundsRestart` counts from any player, only once the round is over, also during a pause. The restart takes one tick: its `rounds_clock` tick is 0.
- A draw counts as a lost round for every team. A match ends only with a won round.
- `Match` brings each unit's counts to its team's: it applies `RoundCountedWonEffect` and `RoundCountedLostEffect` as often as the unit is behind, since the SDK can't give an effect its magnitude, and first `NewMatchEffect` if the unit is ahead, such as at a new match or after a change of team. No rule of the game may refuse one of the three, such as by a tag: the block doesn't try it again, and the unit would show another score than its team. Keep the three `Instant`, and let only the block change `RoundsWon` and `RoundsLost`. A unit whose controller lacks `RoundsMatchAttributeSet` has no `RoundsWon` and `RoundsLost`, and the match counts all the same, in `rounds_score`.
- `Match` without `rounds_match` counts nothing, and without `rounds_pause` it waits for `RoundsRestart`. A game without `Match` in its `tick` plays as with version 1.1.0 of the block, with the same state hashes: each part that a system of the tick declares is in the state, also an empty one.
- A unit without a controller or a body fails the system.

## The tests

`blocks/testbed` copies the block into a small project of its own and plays it through `kepler-runtime`: a hero in a warm region against two foes. A unit at 0 Health goes down and leaves its region; one with lives stands up at its spawn after the delay and enters it again; the last team left wins, whatever its number, and a draw is lost for all; a unit that will stand up keeps its team in; one team alone never ends; a restart starts the next round as the first one; a match counts won rounds, ends with its own effects and starts the next one from zero, and a draw counts for nobody; a pause starts the next round by itself; a unit with `rounds_cue` tells its end once, and never again after a snapshot is loaded or a tick is run again; and the copy of the block, cooked to wasm, gives the same state hashes as native code. Run them with `cargo test -p kepler-blocks-testbed`.

## If the game has these already

The block needs the tag `State.Dead` from the game or another block, such as chase. Two registries can't have the same tag, and two documents can't have the same name. If the game already has an attribute `Health` in another set, add the block with `--without entities/rounds_attribute_set.yaml`, and give each unit's controller `Health` and `StandUpDelay` in the game's own sets. If it has `Match.Won`, `Match.Lost`, `RoundsWon`, `RoundsLost` or a match effect, add it `--without entities/rounds_match.yaml` and write them in the game's own documents. If it has `Round.Won`, `Round.Lost`, `GameplayCue.Round.Won`, `GameplayCue.Round.Lost` or one of the effects, add it `--without entities/rounds_effects.yaml`, and keep the rules above for the game's documents, with the cue effects `Instant`.
