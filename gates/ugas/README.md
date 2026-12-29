# UGAS corpora

The conformance corpora, schemas and genre pack entities of [jbltx/UGAS](https://github.com/jbltx/UGAS) at the release [1.0.0-draft.42](https://github.com/jbltx/UGAS/releases/tag/1.0.0-draft.42), commit [a354ee0](https://github.com/jbltx/UGAS/commit/a354ee01fad5561992f694c102c8d6b5fa312ad6). MIT, see [LICENSE](LICENSE).

Don't edit these files. `cargo xtask gate` checks them against `SHA256SUMS`. For a new version, copy the folders again and write the checksums again:

```bash
cd gates/ugas && LC_ALL=C find conformance genres schemas LICENSE -type f | LC_ALL=C sort | xargs shasum -a 256 > SHA256SUMS
```
