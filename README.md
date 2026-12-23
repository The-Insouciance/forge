# Forge

Forge is a cross-platform command-line tool for development environment diagnostics. `forge inspect` identifies candidate ecosystems using only marker metadata. `forge requirements` reports explicit Rust, Gradle distribution, and Gradle daemon JVM declarations from fixed configuration files. Neither command checks installed tools.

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

`forge requirements` accepts the same directory arguments as `inspect`, including `-- DIRECTORY`. It can report Rust and Gradle declarations together, with a source file and field for each:

- `Cargo.toml`: the package's minimum Rust compiler version. Forge does not resolve workspace inheritance or read `rust-toolchain.toml`.
- `gradle/wrapper/gradle-wrapper.properties`: the selected distribution version from a supported official stable-release URL. This does not require a global `gradle` executable or verify the distribution or wrapper.
- `gradle/gradle-daemon-jvm.properties`: the declared daemon JVM language version, not a Java minimum or the JVM used to launch Gradle. Compilation toolchains, source/target compatibility, other daemon criteria, and the installed environment are not evaluated.

Forge does not execute builds, contact download URLs, or infer Java compatibility from the distribution. See the [specification](docs/specification.md#declared-requirements) for accepted formats, input limits, and how partial results are reported.

The executable is named `forge`, the same as [Foundry's CLI](https://www.getfoundry.sh/introduction/installation). `cargo run` uses the binary from this checkout rather than a `forge` on your `PATH`.

See the [specification](docs/specification.md) for scope and distribution goals, and [CONTRIBUTING.md](CONTRIBUTING.md) for development checks. Forge is licensed under [Apache-2.0](LICENSE).
