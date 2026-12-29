# 8. Frame budgets: lavapipe against `main` now, a real GPU later

Date: 2026-12-29. Status: proposed.

## Question

#520 made the scene pass of the render samples 22 times slower on an Apple M1 Max (#588), and no gate saw it. CI has no graphics card, and `kepler-render-samples --bench` measures only on one. How does a PR fail when it makes a frame much slower?

Two ways were open (#589):

- **A runner with a real GPU** runs `--bench` and holds each stage to the budget in its `stage.toml`, and a frame to 8 ms.
- **A relative check on a software rasterizer** builds the PR and `main` in the same job, runs both on Mesa's lavapipe, and compares their times as ratios, not milliseconds.

## Decision

**Now: the relative check on lavapipe.** It needs nothing from the owner, and it runs on every PR that changes what the samples are built from. **Later: a real GPU** for the absolute budgets, once the owner provides one of the runners below. The two don't replace each other.

`cargo xtask frames` is the part `frames` of the gate, a job of its own in `ci.yml`:

1. It runs only if the PR changes a crate that `kepler-render-samples` is built from (from `cargo metadata`), `Cargo.lock`, the toolchain, `.cargo/`, itself or `samples/render/slower.txt`.
2. It builds the samples for speed twice: the PR, and `main` in a git worktree with its own build folder. Cargo names a crate's files by its path inside the workspace, so one shared folder could take one build for the other.
3. It runs `kepler-render-samples <sample> --bench --raw --cpu --size 640x360 --frames 4 --tries 1` for each sample, three rounds. The two builds take turns one sample at a time, and the first to go alternates. It keeps the fastest time of each case.
4. It fails if the geometric mean of the ratios of all cases is over **1.1**, or one case is over **1.5**. Before it fails, it measures the samples involved again, three more rounds.
5. A PR that makes a case slower on purpose adds `<case> # why` to `samples/render/slower.txt`. That case then counts neither alone nor in the mean. A new line loosens the gate, so `loosening` asks for `gate-review`.

Until the PR that adds it is on `main`, `main`'s samples have no `--raw`: the gate then builds both, says so and passes.

`--cpu` counts the processor time of all the program's threads, from `/proc/self/task/*/schedstat`. lavapipe draws on the processor, so that is its work. Wall time includes the time that other programs take on a shared machine.

## Trial

On the agents' VM: 32 cores, with a load of 25 to 30 from other builds. `LP_NUM_THREADS=4` stood in for CI's four cores. llvmpipe was LLVM 20.1.2.

**Does lavapipe see #520?** `occlusion` at 640 × 360, the commits before and after #520, the fastest of each run:

| `occlusion/scene` | Before #520 | After #520 | Ratio |
|---|---|---|---|
| M1 Max, wall time, 1920 × 1080 (#588) | 0.37 ms | 8.29 ms | 22 |
| lavapipe, wall time, 2 runs | 21.9, 22.5 ms | 37.1, 31.7 ms | 1.4 to 1.7 |
| lavapipe, processor time, 3 runs | 93, 62, 77 ms | 132, 142, 130 ms | 1.4 to 2.3 |

lavapipe sees it, but as 2 times, not 22: the fastest of 130 ms against the fastest of 62. The other cases of `occlusion` draw the scene and a stage, and grew less, 1.0 to 1.8 times: the stages didn't change.

**Noise.** The new gate compared two builds that draw the same: its own commit, and that commit plus a comment. Single cases ranged from 0.69 to 1.28, and one sample was measured again. The geometric mean of all 41 cases was **0.99**. Before the turns and the processor time, four runs of one build in a row differed by up to 1.7 times in one case.

**A slower shader.** Eight more calls of the BRDF per pixel in `shader.wgsl`: the mean was **1.19**, and the gate failed. No case passed 1.5. Only the mean caught it.

**Time.** One run of the gate took 8 minutes here, with one of the two builds from nothing, and 13 minutes when it measured every sample again. A build for speed of the samples from nothing took 1 to 1.5 minutes on 32 cores. On CI's four cores, expect two builds of about 5 minutes each.

## What it misses

**What costs a GPU but not a processor.** #588 was a table that each pixel copied for itself (#596): on a GPU that spills registers and kills occupancy, on a processor it's a copy in a cache. lavapipe saw 2 times what was 22 times. A change of that kind that costs 1.3 times on lavapipe passes, and so do divergence, bandwidth and a mobile GPU's tiling. Only a real GPU sees those.

**Absolute budgets.** A ratio against `main` lets the frame grow 1.09 times per PR without end, and says nothing about the 8 ms. The budgets of `stage.toml` still hold only on a graphics card. A slowdown under the limits shows in the table of each PR, which the coordinator can read.

**Noise on CI.** The limits come from a busier machine than CI's. If the gate fails twice for nothing, raise the limits or the rounds in `xtask/src/frames.rs`, rather than retry until it passes.

## A real GPU

Each would run the same command as a person: `cargo run --release -p kepler-render-samples -- --bench`, which already fails over a budget. It would run nightly and on `workflow_dispatch`, against `main`, not on each PR: a GPU runner is scarce or costs per minute, and a self-hosted one should not run the code of a stranger's PR. What each needs from the owner:

- **A GitHub-hosted GPU runner** (a "larger runner" with an NVIDIA T4, Linux or Windows). As far as we know, larger runners need a repository owned by an organization on GitHub Team or Enterprise Cloud: check the plan first. The organization then creates the runner and pays per minute. It is a VM, so its times vary a little more than a machine's own. Also check that Vulkan works there headless.
- **A self-hosted Mac**, such as the M1 Max of #588. The owner registers it as a runner with a label such as `gpu-mac` (Settings, Actions, Runners), keeps it on and awake, and keeps it from running PRs from forks: in a public repository, only `push`, `schedule` and `workflow_dispatch` should reach it. The budgets were set on that kind of machine, so its numbers mean most.
- **A Bokken GPU VM.** The owner asks for a VM image with a GPU and its driver, and a way for it to reach GitHub to register as a self-hosted runner. The same rules as for the Mac hold. The agents' VM today has no GPU.

The job would be about ten lines in `nightly.yml`:

```yaml
  frame-budgets:
    runs-on: [self-hosted, gpu-mac]
    timeout-minutes: 30
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - run: cargo run --release --locked -p kepler-render-samples -- --bench
```

## Options left out

- **Absolute times on lavapipe**, kept in `gates/baselines/`. They depend on the machine and on its neighbours. CI's machines differ from run to run.
- **Counting instructions**, as `cargo xtask benches` does with callgrind. lavapipe compiles its shaders at run time and runs them on several threads. Under valgrind a frame would take minutes.
- **Running `--bench` in headless Chrome on CI**, as `run.mjs bench` does. It's the same lavapipe below WebGPU, with a browser added.

## What would change it

- A GPU runner: add the nightly job above. Keep the relative check, which still runs on each PR.
- The gate failing for nothing on CI: more rounds, or looser limits.
- A slowdown of a GPU-only kind that passed it: that is the case for the GPU runner, not for tighter limits here.
