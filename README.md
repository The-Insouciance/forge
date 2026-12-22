# Forge

Forge is a cross-platform command-line tool for development environment diagnostics. Today, `forge inspect` identifies candidate project ecosystems from marker files. It does not evaluate requirements or check installed toolchains.

`forge inspect` checks the current directory. Use `forge inspect DIRECTORY` to check a different directory, `forge inspect -- DIRECTORY` for a path beginning with a hyphen, or `forge inspect --help` for help.

With the pinned Rust toolchain available, try this from the Forge checkout:

```sh
cargo run --locked -- inspect
```

```text
Detected candidate ecosystems:
  Rust:
    - Cargo.toml
Project requirements have not been evaluated.
```

The executable is named `forge`, the same as [Foundry's CLI](https://www.getfoundry.sh/introduction/installation). `cargo run` uses the binary from this checkout rather than a `forge` on your `PATH`.

See the [specification](docs/specification.md) for scope and distribution goals, and [CONTRIBUTING.md](CONTRIBUTING.md) for development checks. Forge is licensed under [Apache-2.0](LICENSE).
