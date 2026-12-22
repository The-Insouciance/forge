# Working on Forge

- Keep each change within its issue and the current [specification](docs/specification.md). Keep one Rust package until a concrete need justifies a split. Do not add scaffolding for unimplemented features.
- Use idiomatic Rust and keep first-party code free of `unsafe`. Justify new dependencies and review their licenses, transitive dependencies, and build-time behavior.
- Preserve the boundaries in the [architecture](docs/architecture.md) and [threat model](docs/threat-model.md). Treat repository inputs as untrusted. Do not execute repository code, install tools, or mutate the environment as part of diagnostics. Keep credentials out of commands, logs, diffs, and examples, and leave unrelated files and repositories alone.
- Use the pinned toolchain, add focused regression coverage where appropriate, and run the relevant checks in [CONTRIBUTING.md](CONTRIBUTING.md). Keep documentation aligned with actual behavior and report unrun, pending, and failing checks accurately.
- Work on a feature branch, review the full diff before committing, and submit a focused PR linked to its issue. Follow the substantive review policy in [CONTRIBUTING.md](CONTRIBUTING.md). Do not approve your own changes, act as another reviewer, bypass branch protection, or merge without explicit maintainer authorization.
