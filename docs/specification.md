# Forge specification

Forge will diagnose whether a local development environment meets a project's requirements. The current CLI implements help, version, bounded project discovery, and interpretation of an explicitly declared Rust requirement. It does not inspect the installed environment or evaluate whether requirements are met.

## Project discovery

`forge inspect [DIRECTORY]` checks the selected directory, defaulting to the current directory. Use `forge inspect -- DIRECTORY` for paths beginning with a hyphen, and `forge inspect -h` or `forge inspect --help` for usage. Paths are OS-native. Forge resolves the selected path to a canonical absolute directory using the OS, including following symlinks and root aliases that the OS resolves.

Forge requests metadata for these names directly within that directory, in this order:

| Candidate ecosystem | Marker names |
| --- | --- |
| Java / Gradle | `build.gradle`, `build.gradle.kts`, `settings.gradle`, `settings.gradle.kts` |
| Rust | `Cargo.toml` |
| C/C++ / CMake | `CMakeLists.txt` |

Lookup uses the filesystem's path semantics, including its case rules. Forge does not enumerate entries, search parents or siblings, descend into subdirectories, or read or parse marker contents. Only regular files count. Marker symlinks (including dangling links), Windows reparse points, directories, and other unsupported types are reported as skipped. Marker symlinks on Windows are reported as reparse points.

The report groups recognized markers by ecosystem and lists skipped and unavailable observations separately. A candidate is not proof of valid project configuration or a buildable environment. No supported marker is required for a successful inspection.

| Exit status | Meaning |
| --- | --- |
| `0` | Inspection completed without unavailable observations, even if markers were absent or skipped. |
| `1` | The root could not be inspected, at least one marker's metadata was unavailable, or output failed. |
| `2` | Invalid command-line usage. |

Reports go to stdout, including partial reports; root and usage errors go to stderr. See the [threat model](threat-model.md) for pathname resolution limitations.

## Rust requirements

`forge requirements [DIRECTORY]` uses the same OS-native directory arguments and root alias policy as `inspect`. It defaults to the current directory, accepts `-- DIRECTORY` for paths beginning with a hyphen, and supports `-h` and `--help`. Unlike `inspect`, it reads contents, but only from a regular, non-reparse `Cargo.toml` directly in the selected directory.

Forge interprets the [Cargo `[package].rust-version` field](https://doc.rust-lang.org/cargo/reference/rust-version.html) as a declared minimum supported compiler version. It accepts a TOML string with one to three dot-separated ASCII decimal components without leading zeroes, each in the range of an unsigned 64-bit integer. The report fills omitted minor and patch components with zero. Operators, wildcards, prerelease identifiers and build metadata are not part of the bare form. A non-bare declaration is reported as unsupported only if the whole value passes the compatibility rules of the pinned Cargo version. Malformed values are errors, even if they start with a valid number.

The report identifies the field and file without printing arbitrary manifest values. Workspace inheritance is recognized but not resolved. A virtual workspace has no package of its own; `[workspace.package]` is not a requirement for all members. Forge does not search parent directories, inspect workspace members, infer a minimum from an edition, interpret Gradle or CMake requirements, or read `rust-toolchain` or `rust-toolchain.toml`. A selected toolchain and a minimum supported compiler are different declarations. Forge does not validate the full Cargo schema or determine whether a package is buildable.

The manifest must be UTF-8; a leading UTF-8 BOM and CRLF are supported. Forge reads at most 1 MiB plus one byte to detect overflow and will not parse an oversized prefix. TOML parsing also limits lexical tokens and structural depth; see the [threat model](threat-model.md#cargo-manifest-input) for details.

| Exit status | Meaning |
| --- | --- |
| `0` | Report completed: declared, not declared, missing manifest, skipped file type, virtual workspace, or recognized unsupported declaration. Missing or skipped input is not evidence that any requirement is met. |
| `1` | The directory or manifest could not be accessed, relevant data is invalid, a resource limit was exceeded, or output failed. |
| `2` | Invalid command-line usage. |

Reports go to stdout; errors go to stderr. A manifest that disappears after initial lookup is reported as inaccessible rather than silently counted as missing.

## Diagnostic boundaries

- Diagnostics must be read-only and work without mandatory accounts, telemetry, or network access. Package installation and environment mutation are outside the MVP.
- Repository contents, including the future `forge.toml` project configuration, are untrusted data. Forge must not automatically execute repository scripts or build configurations.
- Diagnostics must distinguish declared requirements from inferred ones. Ambiguous, unavailable, or unverified data must be reported as such, not turned into a definite requirement or conclusion.
- Human-readable and machine-readable diagnostic output are planned. Remediation planning and execution are future capabilities, each requiring separate review. A GUI is outside the initial scope.

## Distribution goals

Intended native release targets are `aarch64-apple-darwin`, `x86_64-apple-darwin`, `aarch64-pc-windows-msvc`, `x86_64-pc-windows-msvc`, and ARM64 and x64 Linux. The Linux linking strategy and minimum supported OS versions are decisions for a later release-engineering mission and must be verified there; a Rust build alone does not imply a static or universally compatible executable.

The goal is verifiable precompiled executables available by command name without Rust or Cargo, with clear installation, update, and removal procedures. Homebrew, WinGet, AUR, and Fedora-compatible distribution are future work; there are no installers or release packages now.

Foundry also installs a `forge` executable. A single `PATH` search cannot select both executables unambiguously by the same name. Future installers must detect and explain conflicts rather than silently overwriting another binary, changing `PATH` precedence, or removing another application's files. Use organization-specific package identifiers where necessary; Homebrew and Arch already use `forge` for ArrayFire's unrelated visualization library. A distinct package identifier does not resolve an executable collision.
