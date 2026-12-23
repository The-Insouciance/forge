# Forge

Forge is a cross-platform command-line tool for development environment diagnostics. `forge inspect` identifies candidate ecosystems using only marker metadata. `forge requirements` reads one `Cargo.toml` and reports the package's explicitly declared minimum Rust version. Neither command checks installed tools.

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

Run `cargo run --locked -- requirements` to read the current directory's `Cargo.toml`:

```text
Declared requirements:
  Rust >= 1.100.1
    Source: Cargo.toml [package].rust-version

Local environment has not been evaluated.
```

`forge requirements` accepts the same directory arguments as `inspect`, including `-- DIRECTORY`. It does not resolve workspace inheritance or read `rust-toolchain.toml`: a minimum supported compiler is not an exact toolchain selection or a buildability check. See the [specification](docs/specification.md#rust-requirements) for input limits and exit statuses.

The executable is named `forge`, the same as [Foundry's CLI](https://www.getfoundry.sh/introduction/installation). `cargo run` uses the binary from this checkout rather than a `forge` on your `PATH`.

See the [specification](docs/specification.md) for scope and distribution goals, and [CONTRIBUTING.md](CONTRIBUTING.md) for development checks. Forge is licensed under [Apache-2.0](LICENSE).
