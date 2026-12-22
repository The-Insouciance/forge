# Forge

Forge is a cross-platform command-line tool for checking whether a local development environment meets a project's requirements. The current foundation supports help (`--help`, `-h`, or no arguments) and version (`--version` or `-V`); it does not run diagnostics yet.

With the pinned Rust toolchain available, try it from a checkout:

```sh
cargo run --locked -- --help
cargo run --locked -- --version
```

The executable is named `forge`, the same as [Foundry's CLI](https://www.getfoundry.sh/introduction/installation). `cargo run` uses the binary from this checkout rather than a `forge` on your `PATH`.

See the [specification](docs/specification.md) for scope and distribution goals, and [CONTRIBUTING.md](CONTRIBUTING.md) for development checks. Forge is licensed under [Apache-2.0](LICENSE).
