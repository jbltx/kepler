# 7. Versioned docs: the engine builds bundles, the Cloud site renders them

Date: 2026-12-29. Status: accepted by the owner.

## Question

Where do the engine's docs live, and how do they reach the website, which kepler-cloud builds and deploys?

## Decision

**This repository owns the content. kepler-cloud owns the site.**

- **Guide.** User docs live in `docs/guide/`, apart from the design docs (plan, decisions, architecture). Plain Markdown: CommonMark with GFM, front matter with `title`, `order` and `section`, and callouts as directives (`:::note`, `:::warning`). No MDX: rendering a bundle must not run code from it. A `nav.json` gives the order of sections.
- **API reference.** Rustdoc HTML as it comes, built with `--extend-css` and a stylesheet from kepler-cloud. Rustdoc's JSON is nightly only and changes format often.
- **Bundle.** At each engine release, CI builds `kepler-docs-<version>.tar.gz` (the guide, `nav.json`, the rustdoc HTML and a `manifest.json` with `format: 1`, version, engine commit and date) and attaches it to the GitHub release. `versions.json` lists the released versions, which one is latest, and each bundle's sha256 and size.
- **Delivery.** The site fetches bundles when it builds, since a released version never changes. After a release, CI sends `repository_dispatch` with type `docs-release` to kepler-cloud, which rebuilds. That needs a token with `contents: write` on kepler-cloud only, stored as a secret here.
- **kepler-cloud** renders the guide in its design system under `/docs/<version>/`, serves the API pages under `/docs/<version>/api/`, and owns search, the version switcher and deployment.

## Why

The engine's docs change with its code, so they're versioned with it. The site's design, search and hosting change on their own schedule, and they belong with the Cloud. Plain Markdown and static HTML keep the boundary a file format, not shared code.
