# Forge

Forge is a cross-platform command-line tool for development environment diagnostics. `forge inspect` identifies candidate ecosystems using only marker metadata. `forge requirements` reports explicit Rust, Gradle distribution, Gradle daemon JVM, and CMake declarations from fixed configuration files. `forge doctor` checks a Rust or CMake minimum, a Gradle Wrapper distribution pin, or a Gradle daemon JVM language version against a value you supply. None of these commands checks installed tools.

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

Both Rust modes read only the selected directory's `Cargo.toml`. All doctor modes default to the current directory. After the version option and its value (if any), pass `DIRECTORY` or use `-- DIRECTORY` for a path beginning with a hyphen. An explicit Rust version must use three ASCII decimal components, with no leading zeroes or suffixes.

To compare ordinary `rustc --version` output, run a compiler you already trust by absolute path from a trusted directory, not from the checkout you want to inspect:

```sh
(cd /path/to/trusted-directory && /path/to/trusted/toolchain/bin/rustc --version) |
  /path/to/forge doctor --rustc-version-stdin /path/to/project
```

You run the compiler; Forge only reads its text. You can also redirect a saved record with `< version.txt`. In either case the text is not proof of what is installed, and a result of “meets” does not prove the project will build. Forge rejects terminal input, reads at most 140 bytes plus one overflow-detection byte, and requires EOF to confirm there are no extra lines. A pipe whose writer never closes can block; there is no timeout. See the [Rust version diagnostic specification](docs/specification.md#rust-version-diagnostic) for accepted records and exit statuses.

For example, in a GitHub Actions job that already has Forge available, check the Android project's wrapper pin before running the build:

```sh
forge doctor --gradle-distribution-version 8.14.3 "$GITHUB_WORKSPACE/android"
```

This succeeds when `distributionUrl` selects exactly `8.14.3` from a supported official URL. Either the `-bin` or `-all` archive matches; `8.14` and `8.14.0` are different pins. The [wrapper distribution diagnostic](docs/specification.md#gradle-distribution-version-diagnostic) reads only `gradle/wrapper/gradle-wrapper.properties`, never stdin. It does not download or verify an artifact or run the wrapper.

If a project declares `toolchainVersion=17` in `gradle/gradle-daemon-jvm.properties`, try:

```sh
cargo run --locked -- doctor --gradle-daemon-jvm-version 21 /path/to/project
```

```text
User-provided Java language version: 21
Declared Gradle daemon JVM language version: 17
Source: gradle/gradle-daemon-jvm.properties toolchainVersion
Result: the supplied version differs from the declared language version.
This check compares only the declared field, not installed Java or other daemon criteria.
```

This exits with status 3 because 17 is an exact version declaration, not a minimum. The [Gradle daemon JVM diagnostic](docs/specification.md#gradle-daemon-jvm-version-diagnostic) reads only that properties file and never reads stdin.

For a project whose `CMakeLists.txt` starts with `cmake_minimum_required(VERSION 3.20...4.0)`, run:

```sh
cargo run --locked -- doctor --cmake-version 4.1.0 /path/to/project
```

```text
User-provided CMake version: 4.1.0
Declared CMake minimum: 3.20
Source: CMakeLists.txt cmake_minimum_required(VERSION)
Declared policy compatibility version: 4.0
Result: the supplied version meets the declared minimum.
This check does not verify installed CMake, effective policies, or buildability.
```

This exits with status 0 because `4.1.0` is above `3.20`. The `4.0` endpoint is policy compatibility information, not a ceiling. The explicit option accepts two to four numeric components without leading zeros and does not read stdin.

To compare a plain CMake version banner instead, run a CMake executable you already trust by absolute path from a trusted directory:

```sh
(cd /path/to/trusted-directory && /path/to/trusted/bin/cmake --version) |
  /path/to/trusted/forge doctor --cmake-version-stdin /path/to/project
```

You run CMake; Forge reads only the supplied text and the selected `CMakeLists.txt`. You can also redirect a saved banner. The stdin option accepts a three-component release version with or without the standard Kitware footer. Forge rejects terminal input and needs EOF to confirm the complete record, so a stalled pipe can block. A banner does not prove what is installed or whether its producer succeeded, and meeting the minimum does not verify the build. See the [CMake diagnostic specification](docs/specification.md#cmake-version-diagnostic) for the exact format and limits.

[Direct installers](docs/installers.md) can install a verified, prebuilt archive
as `insouciance-forge` without Rust. There are no published Forge releases yet.

The archive executable is named `forge`, the same as [Foundry's CLI](https://www.getfoundry.sh/introduction/installation). `cargo run` uses the binary from this checkout rather than a `forge` on your `PATH`.

See the [specification](docs/specification.md) for scope and distribution goals, and [CONTRIBUTING.md](CONTRIBUTING.md) for development checks. Forge is licensed under [Apache-2.0](LICENSE).
