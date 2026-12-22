# Contributing to Forge

Start with an issue that defines the problem and scope. Keep changes on a focused feature branch and open a pull request against `main` with a closing reference to the issue. The primary maintainer is [@itssuross](https://github.com/itssuross), who is responsible for correctness and final merge authorization.

All changes to `main` go through pull requests. Branch protection requires the branch to be up to date, all seven CI checks to pass, and review conversations to be resolved. Force pushes and branch deletion are blocked without bypasses. Squash is the only merge method, and auto-merge is disabled.

Every change needs substantive review before merge authorization, even though GitHub requires zero approving reviews. Independent review may be AI-assisted; independent human review is encouraged when available. Additional qualified human review is strongly recommended for security-sensitive changes, especially installation, privilege boundaries, subprocess execution, and environment remediation. Neither passing CI nor AI-assisted review alone proves correctness. Agents may merge only with explicit maintainer authorization and must not approve on anyone else's behalf.

For Rust changes, use Rust 1.100.1 with rustfmt and Clippy, as pinned in `rust-toolchain.toml`, and run these checks before opening a pull request:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo build --locked --release
```

Exercise the release binary from the build directory when changing CLI behavior, not a `forge` resolved from your regular `PATH`. Tests should not depend on the network, local ecosystem installations, or a contributor's filesystem layout. Report the checks and platforms you actually verified.

Native CI is the primary cross-platform check on x64 and ARM64 for macOS, Windows, and Linux. Contributor testing on physical machines, including Windows x64, Arch Linux x64, and Fedora Linux x64, is useful but not required for routine PRs. CI does not establish compatibility with every OS release, distribution, or hardware configuration. Release artifacts, installation, PATH integration, updates, and removal need separate verification.

Forge is developed with AI-assisted tools. Contributors remain responsible for understanding, reviewing, and testing every change they submit, including generated code and documentation.
