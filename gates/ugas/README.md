# UGAS corpora

The conformance corpora, schemas and genre pack entities of [jbltx/UGAS](https://github.com/jbltx/UGAS) at 1.0.0-draft.37, commit [53c394f](https://github.com/jbltx/UGAS/commit/53c394f2e692cf11cb9e797978706a0e974f8d36). MIT, see [LICENSE](LICENSE).

Don't edit these files. `cargo xtask gate` checks them against `SHA256SUMS`. For a new version, copy the folders again and write the checksums again:

```bash
cd gates/ugas && LC_ALL=C find conformance genres schemas LICENSE -type f | LC_ALL=C sort | xargs shasum -a 256 > SHA256SUMS
```
