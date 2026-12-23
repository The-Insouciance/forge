# Architecture

Forge is one Rust package, `insouciance-forge`, with a `forge` binary. The CLI parses OS-native arguments, formats reports, and sets exit statuses. Shared filesystem code resolves directory roots and classifies file types. Discovery returns structured observations from a fixed set of direct metadata lookups. It neither reads manifests nor formats output.

The requirements command uses a separate bounded reader for the fixed `Cargo.toml`. Only after validating the opened file does it return bytes to a pure interpreter. The interpreter reports a typed, declared Rust minimum with fixed file and field provenance, or an explicit absence, unsupported declaration, or data error. Neither the reader nor the interpreter prints output.

The TOML reader uses only the parsing features of `toml` and the event interface from its companion `toml_parser`. The interpreter uses Cargo's `semver` parser to distinguish valid but unsupported compatibility forms from invalid Rust version declarations. Unix uses `libc` for portable open flags; Windows uses `winapi-util` for a safe handle-type check. All first-party Rust remains free of unsafe code.

As diagnostics are introduced, keep these responsibilities separate:

- **CLI:** Interpret arguments, present results, and choose exit statuses.
- **Repository discovery:** Identify candidate ecosystems from the [fixed marker set](specification.md#project-discovery). Finding a marker does not validate project configuration or authorize reading or executing it.
- **Requirement interpretation:** Keep bounded input separate from parsing and retain the source and certainty of each requirement.
- **Local environment inspection:** Collect relevant observations using narrow platform interfaces, reporting missing or inaccessible data explicitly.
- **Diagnostic evaluation:** Compare requirements with observations without performing I/O. Feed it synthetic or recorded, sanitized observations in tests so evaluation does not depend on the machine's installed tools.
- **Future remediation and platform adapters:** Keep OS-specific observations behind focused adapters. Keep any later remediation planning separate from diagnostics, and any execution separate from planning.

These are design boundaries, not a module layout or a public API. Add code and interfaces as they become necessary. See the [threat model](threat-model.md) for corresponding security constraints.
