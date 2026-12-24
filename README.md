# Forge

Forge is a cross-platform command-line tool for development environment diagnostics. `forge inspect` identifies candidate ecosystems using only marker metadata. `forge requirements` reports explicit Rust, Gradle distribution, Gradle daemon JVM, and CMake declarations from fixed configuration files. `forge doctor` compares a Rust compiler version you supply against the project's declared Rust minimum. None of these commands checks installed tools.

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

`forge requirements` accepts the same directory arguments as `inspect`, including `-- DIRECTORY`. It can report declarations together, with a source file and field for each:

- `Cargo.toml`: the package's minimum Rust compiler version. Forge does not resolve workspace inheritance or read `rust-toolchain.toml`.
- `gradle/wrapper/gradle-wrapper.properties`: the selected distribution version from a supported official stable-release URL. This does not require a global `gradle` executable or verify the distribution or wrapper.
- `gradle/gradle-daemon-jvm.properties`: the declared daemon JVM language version, not a Java minimum or the JVM used to launch Gradle. Compilation toolchains, source/target compatibility, other daemon criteria, and the installed environment are not evaluated.
- `CMakeLists.txt`: a literal leading `cmake_minimum_required(VERSION 3.20)` or range such as `cmake_minimum_required(VERSION 3.20...4.0)`. The optional endpoint is policy compatibility information, not an upper bound on CMake versions. Forge does not evaluate dynamic declarations, validate the script, or infer C/C++ compiler or language-standard requirements.

Forge does not execute builds or CMake, contact download URLs, or infer Java compatibility from the distribution. See the [specification](docs/specification.md#declared-requirements) for accepted formats, input limits, exit statuses, and how partial results are reported.

For example, to see whether the Rust `1.100.0` version pinned in a CI job meets this checkout's declared minimum, run:

```sh
cargo run --locked -- doctor --rustc-version 1.100.0
```

```text
User-provided Rust compiler version: 1.100.0
Declared Rust minimum: 1.100.1
Source: Cargo.toml [package].rust-version
Result: the supplied version falls below the declared minimum.
This check does not establish buildability or full project compatibility.
```

`doctor` reads only the selected directory's `Cargo.toml`. It defaults to the current directory and accepts `DIRECTORY` or `-- DIRECTORY` after the required `--rustc-version VERSION`. The version must use three ASCII decimal components, with no leading zeroes or suffixes. A result of “meets” says nothing about which compiler is installed or whether the project will build. See the [Rust version diagnostic specification](docs/specification.md#rust-version-diagnostic) for the exit statuses and unknown results.

The executable is named `forge`, the same as [Foundry's CLI](https://www.getfoundry.sh/introduction/installation). `cargo run` uses the binary from this checkout rather than a `forge` on your `PATH`.

See the [specification](docs/specification.md) for scope and distribution goals, and [CONTRIBUTING.md](CONTRIBUTING.md) for development checks. Forge is licensed under [Apache-2.0](LICENSE).
