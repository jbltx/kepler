# UGAS corpora

The conformance corpora, schemas and genre pack entities of [jbltx/UGAS](https://github.com/jbltx/UGAS) at the release [1.0.0-draft.41](https://github.com/jbltx/UGAS/releases/tag/1.0.0-draft.41), commit [763cc43](https://github.com/jbltx/UGAS/commit/763cc43182dabd2de4ab8cfa3bba26d85595c315). MIT, see [LICENSE](LICENSE).

Don't edit these files. `cargo xtask gate` checks them against `SHA256SUMS`. For a new version, copy the folders again and write the checksums again:

```bash
cd gates/ugas && LC_ALL=C find conformance genres schemas LICENSE -type f | LC_ALL=C sort | xargs shasum -a 256 > SHA256SUMS
```
