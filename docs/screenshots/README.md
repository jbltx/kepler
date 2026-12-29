# Screenshots

Pictures that show a change, linked from its PR. Stored with Git LFS, so a clone without LFS gets small pointer files.

- One folder per PR topic, such as `docs/screenshots/gtao-steps/`. Name files by what they show: `before.png`, `after.png`, `split.png`.
- PNG, at most 1280 pixels wide. Make them with the samples, for example `cargo run --release -p kepler-render-samples -- occlusion --picture docs/screenshots/gtao-steps/after.png`.
- In the PR body, link the file of the PR's commit through LFS's media URL, so GitHub shows it inline: `![after](https://media.githubusercontent.com/media/jbltx/kepler/<commit>/docs/screenshots/<topic>/after.png)`.
