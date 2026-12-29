#!/usr/bin/env bash
# Prints `true` if every file that changed since the commit `$1` is only read by people and by the
# rules, and `false` otherwise. CI then runs only the rules on that PR: see the job `scope` in
# .github/workflows/ci.yml. Plain bash, so that CI knows it before it builds anything.
#
# Nothing in `docs/` is built or read by a test. `cargo xtask rules` checks the guide there, the
# change files in `.changeset/` and the review record. A Markdown file at the root, such as
# AGENTS.md, is read by nothing either. Any other path, or no change at all, gives `false`.
set -euo pipefail

base=${1:?usage: xtask/docs-only.sh <base commit>}
list=$(mktemp)
trap 'rm -f "$list"' EXIT
# Without renames, a file moved from `crates/` to `docs/` shows both of its paths.
git diff --name-only --no-renames -z "$base" HEAD -- >"$list"

docs=false
while IFS= read -r -d '' file; do
    case $file in
    docs/* | .changeset/*.md) ;;
    */*)
        echo false
        exit 0
        ;;
    *.md) ;;
    *)
        echo false
        exit 0
        ;;
    esac
    docs=true
done <"$list"
echo "$docs"
