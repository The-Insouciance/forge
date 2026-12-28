# Contributing to Forge

Start with an issue that defines the problem and scope. Keep changes on a focused feature branch and open a pull request against `main` with a closing reference to the issue. The primary maintainer is [@itssuross](https://github.com/itssuross), who is responsible for correctness and final merge authorization.

All changes to `main` go through pull requests. Branch protection requires an up-to-date branch, resolved review conversations, and five passing GitHub Actions checks: formatting and native Linux and Windows jobs on x64 and ARM64. Force pushes and branch deletion are blocked without bypasses. Squash is the only merge method, and auto-merge is disabled.

Every change needs substantive independent review before merge authorization, even though GitHub requires zero approving reviews. Independent review may be AI-assisted; independent human review is encouraged when available. Additional qualified human review is strongly recommended for security-sensitive changes, especially installation, privilege boundaries, subprocess execution, and environment remediation. Neither passing CI nor AI-assisted review alone proves correctness. Agents may merge only with explicit maintainer authorization and must not approve on anyone else's behalf.

For Rust changes, use the stable compiler, rustfmt and Clippy pinned in `rust-toolchain.toml`, and run these checks before opening a pull request:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo build --locked --release
```

Exercise the release binary from the build directory when changing CLI behavior, not a `forge` resolved from your regular `PATH`. Tests should not depend on the network, local ecosystem installations, or a contributor's filesystem layout. Report the checks and platforms you actually verified.

Native CI covers x64 and ARM64 on macOS, Windows, and Linux. Both hosted macOS jobs remain configured but are advisory for development merges. For relevant application changes, verify locally on native macOS ARM64. Treat unavailable hosted runners as missing verification, not as implementation failures or passing checks. Known unresolved implementation failures block merging even if the affected check is advisory. Native macOS x64 compatibility has not yet been successfully verified.

Additional testing on physical machines, including Windows x64, Arch Linux x64, and Fedora Linux x64, is useful but not required for routine PRs. CI does not establish compatibility with every OS release, distribution, or hardware configuration. Before publishing a stable release that claims support for all six combinations, verify each successfully on native hardware or a native runner. Release artifacts, installation, PATH integration, updates, and removal need separate verification.

Required checks run on every PR to `main` without path filters. A newer push supersedes the older run for that PR; main commits keep their own evidence. The native jobs also verify the release archive locally on each runner, without uploading it. Linux additionally retains the GNU development checks and runs the same suite and release smoke contract with musl. The jobs are short and there is no shared Cargo build cache: a restore/upload cycle has not been shown to save time, and build output depends on the host architecture, target, toolchain and linker settings.

For an identified transient runner or service failure, rerun only the affected job or `gh run rerun RUN_ID --failed` once capacity is restored. Do not rerun passing jobs or repeatedly dispatch equivalent runs for unavailable runners. Keep native Apple Silicon local evidence and leave native Intel open if the hosted Intel job never starts. Neither Rosetta nor a cross-build closes that gate.

Forge is developed with AI-assisted tools. Contributors remain responsible for understanding, reviewing, and testing every change they submit, including generated code and documentation.
