# Forge specification

Forge will diagnose whether a local development environment meets a project's requirements. Java/Gradle, Rust, and C/C++/CMake are the initial ecosystems on the roadmap. The current CLI implements only help and version; it does not inspect projects or environments.

## Diagnostic boundaries

- Diagnostics must be read-only and work without mandatory accounts, telemetry, or network access. Package installation and environment mutation are outside the MVP.
- Repository contents, including the future `forge.toml` project configuration, are untrusted data. Forge must not automatically execute repository scripts or build configurations.
- Diagnostics must distinguish declared requirements from inferred ones. Ambiguous, unavailable, or unverified data must be reported as such, not turned into a definite requirement or conclusion.
- Human-readable and machine-readable diagnostic output are planned. Remediation planning and execution are future capabilities, each requiring separate review. A GUI is outside the initial scope.

## Distribution goals

Intended native release targets are `aarch64-apple-darwin`, `x86_64-apple-darwin`, `aarch64-pc-windows-msvc`, `x86_64-pc-windows-msvc`, and ARM64 and x64 Linux. The Linux linking strategy and minimum supported OS versions are decisions for a later release-engineering mission and must be verified there; a Rust build alone does not imply a static or universally compatible executable.

The goal is verifiable precompiled executables available by command name without Rust or Cargo, with clear installation, update, and removal procedures. Homebrew, WinGet, AUR, and Fedora-compatible distribution are future work; there are no installers or release packages now.

Foundry also installs a `forge` executable. A single `PATH` search cannot select both executables unambiguously by the same name. Future installers must detect and explain conflicts rather than silently overwriting another binary, changing `PATH` precedence, or removing another application's files. Use organization-specific package identifiers where necessary; Homebrew and Arch already use `forge` for ArrayFire's unrelated visualization library. A distinct package identifier does not resolve an executable collision.
