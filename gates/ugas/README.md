# UGAS corpora

The conformance corpora, schemas and genre pack entities of [jbltx/UGAS](https://github.com/jbltx/UGAS) at 1.0.0-draft.39 plus [jbltx/ugas#415](https://github.com/jbltx/ugas/pull/415), commit [5fcf150](https://github.com/jbltx/UGAS/commit/5fcf1507a5af875a166316f40b17d4f7a24dde98) on `main`. MIT, see [LICENSE](LICENSE).

Don't edit these files. `cargo xtask gate` checks them against `SHA256SUMS`. For a new version, copy the folders again and write the checksums again:

```bash
cd gates/ugas && LC_ALL=C find conformance genres schemas LICENSE -type f | LC_ALL=C sort | xargs shasum -a 256 > SHA256SUMS
```
