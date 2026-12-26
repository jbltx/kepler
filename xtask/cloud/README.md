# Cloud environments

Create two environments for [Claude cloud sessions](https://code.claude.com/docs/en/cloud-environments). Keep the default network access, and set no variables. Paste one of these as the setup script.

**`kepler-sim`**, for `crates/sim`, `crates/author` and the gates:

```bash
#!/bin/bash
set -e
seed=$(find / -maxdepth 5 -path '*/xtask/cloud/setup.sh' -not -path '/proc/*' 2>/dev/null | head -1)
[ -n "$seed" ] || { git clone -q --depth 1 https://github.com/jbltx/kepler /tmp/kepler; seed=/tmp/kepler/xtask/cloud/setup.sh; }
bash "$seed" sim
```

**`kepler-present`**, for `crates/present` and the editor: the same with `present` in the last line.

What the script does: it installs the pinned toolchain, points every checkout at one build folder in `/opt/kepler`, and builds what the gate needs, most useful part first. A session then only compiles our own crates.

It stops building after 240 seconds, because the cloud only keeps the result if setup ends within about five minutes. What didn't fit is built in the session, when it's needed.

The cloud keeps the result for about two days. The workflow `cloud.yml` runs the script on a clean machine every night, and on PRs that change it.
