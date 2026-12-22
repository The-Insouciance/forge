# Contributing to Forge

Start with an issue that defines the problem and scope. Keep implementation and documentation in a focused feature branch, and open a pull request against `main` with a closing reference to the issue. Avoid unrelated changes and request independent human review before merging. The GitHub development lead is [@itssuross](https://github.com/itssuross).

Use Rust 1.100.1 with rustfmt and Clippy, as pinned in `rust-toolchain.toml`. Run these checks before opening a pull request:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo build --locked --release
```

Exercise the release binary from the build directory when changing CLI behavior, not a `forge` resolved from your regular `PATH`. Tests should not depend on the network, local ecosystem installations, or a contributor's filesystem layout. Report the platform and checks you actually ran; leave other platforms to native CI or separate verification.

Forge is developed with AI-assisted tools. Contributors remain responsible for understanding, reviewing, and testing every change they submit, including generated code and documentation.
