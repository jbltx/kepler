# Fuzz targets

Each target feeds libFuzzer's bytes to a decoder that takes bytes from outside. A panic, a timeout of
10 s or more than 2 GiB is a finding.

| Target | What | Also checks |
|---|---|---|
| `snapshot` | `World::load` of a UGAS world, then `check` | A save after the load gives the same bytes |
| `replay` | `Replay::from_bytes` | It writes and reads back the same, and plays without a panic |
| `protocol` | The hub's `Call` and `FromHub` in JSON | They write and read back the same |
| `ugas_document` | `kepler_content::check` of YAML or JSON, then `load` | |

`snapshot` and `replay` check a checksum first, which the fuzzer can't guess. An input whose first
byte is even gets a right header: the rest is the body. Real files start with `K` and stay as they
are. The targets write their own seeds, such as a save, so the seeds follow the format.

```bash
cargo xtask fuzz                         # all targets, 30 s, at the same time: the gate of a PR
cargo xtask fuzz --seconds 900           # longer, as the nightly run does
cargo xtask fuzz --run snapshot <file>   # one input again
```

It builds with the pinned stable toolchain, without a sanitizer. `cargo fuzz run <target>` works
too if you have cargo-fuzz and a nightly toolchain.

## A finding

The gate prints the input in base64, and CI attaches it as the artifact `fuzz`. Fix the bug, then
add the input to `regressions/<target>/` with a name that says what it was. Each run tries those
first, so the bug can't come back.

An input stays only as long as its format: after a change of the snapshot or replay format, the
decoder refuses it at the header.
