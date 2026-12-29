# Transport trial

The code behind [decision 5](../../docs/decisions/0005-transport.md). It isn't part of the workspace.

- `bench`: a lossy UDP relay, and an echo test for UDP, WebTransport (wtransport), WebRTC (str0m) and TCP (smoltcp over the relay). `bench browser` serves a page that runs the test in a browser.
- `sizes`: the smallest echo servers and browser clients, for crate counts and sizes.
- `run.sh`: the native runs. `results/`: what they printed.

smoltcp's minimum RTO is 1 s. The trial set it to Linux's 200 ms: copy `smoltcp-0.14.0` from the cargo registry to `trial/transport/smoltcp`, and in `src/socket/tcp.rs` set `RTTE_MIN_RTO` to 200.

```sh
cd bench && cargo build --release
../run.sh
./target/release/bench browser 0.02 20 600 1 <this machine's IP> ws,wt-dgram,wt-stream,rtc-unrel,rtc-rel
# then open the printed http://localhost URL; the first test only warms the page up
```

The browser clients need `RUSTFLAGS=--cfg=web_sys_unstable_apis` for WebTransport.
