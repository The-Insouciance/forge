# Architecture

Forge is one Rust package, `insouciance-forge`, with a `forge` binary. Keep it as one package until a concrete need justifies a split; do not add scaffolding for unimplemented features. The CLI parses OS-native arguments, formats reports, and sets exit statuses. Shared filesystem code resolves directory roots and classifies file types. Discovery returns structured observations from a fixed set of direct metadata lookups. It neither reads manifests nor formats output.

The requirements command opens the selected directory and uses a shared bounded reader for four fixed sources: `Cargo.toml`, the Gradle wrapper properties, the Gradle daemon JVM properties, and `CMakeLists.txt`. The reader checks one component at a time, opens nested entries relative to directory handles, and validates opened files before reading. Each source is read and interpreted independently; a failure does not prevent another source from being read. The resulting observations carry source identity and typed declarations, absences, unsupported states, or errors. The CLI alone formats them and assigns exit statuses.

The Cargo interpreter uses only the parsing features of `toml` and the event interface from its companion `toml_parser`. It uses Cargo's `semver` parser to distinguish valid but unsupported compatibility forms from invalid Rust version declarations. The Gradle interpreter uses a separate Java properties parser that validates entries but retains only the effective value for the requested field. The parser handles Latin-1 bytes and Java UTF-16 escape units without a second general-purpose parser dependency.

`doctor` uses the same root handling, bounded reader and typed observations as `requirements`, but selects only one source. The CLI validates all arguments before opening a root or reading stdin. Only the Rust and CMake stdin modes read stdin. They reject a terminal and share an unbuffered, bounded stream reader, but each validates the complete record with its own pure parser before project observation. Both Rust modes select Cargo. Both stable Rust version sources and the normalized minimum share the same numeric version type. A recognized non-stable channel bypasses the comparison, not Cargo observation.

The Gradle distribution mode selects only the wrapper properties file and never reads stdin. The bounded argument goes through the same version parser as the distribution interpreter and must yield a supported stable version. Equality on the shared Gradle version type preserves the distinction between a missing patch component and zero.

The Gradle daemon JVM mode selects only the daemon properties file and never reads stdin. The supplied and declared language versions share the Java language version type and are compared for equality. Version comparisons do not make filesystem or environment observations. The CLI labels supplied versions or channels, preserves the reason when a comparison is unavailable, and maps outcomes to exit statuses.

The CMake interpreter walks only the leading lexical portion of the bounded input. It returns a typed minimum and a separate optional policy endpoint. It neither evaluates arguments nor follows commands to other files, and does not depend on a CMake installation or an external parser. Both CMake doctor modes select only `CMakeLists.txt`. The explicit option validates a canonical numeric argument; the stdin option validates the release form of the plain banner, including the exact footer if present. Both reuse the numeric parser used by declarations. Comparison uses the four zero-padded components of the supplied and minimum versions, not the stored component count or the policy endpoint.

Unix uses `rustix` with its libc backend for safe `openat` and `fstatat` calls, and `libc` for the macOS search-open flag. Windows uses `fs_at` for safe handle-relative `NtCreateFile` calls and `winapi-util` for disk-handle validation. All first-party Rust remains free of unsafe code.

As diagnostics are introduced, keep these responsibilities separate:

- **CLI:** Interpret arguments, present results, and choose exit statuses.
- **Repository discovery:** Identify candidate ecosystems from the [fixed marker set](specification.md#project-discovery). Finding a marker does not validate project configuration or authorize reading or executing it.
- **Requirement interpretation:** Keep bounded input separate from parsing and retain the source and certainty of each requirement.
- **Local environment inspection:** Collect relevant observations using narrow platform interfaces, reporting missing or inaccessible data explicitly.
- **Diagnostic evaluation:** Compare requirements with observations without performing I/O. Feed it synthetic or recorded, sanitized observations in tests so evaluation does not depend on the machine's installed tools.
- **Future remediation and platform adapters:** Keep OS-specific observations behind focused adapters. Keep any later remediation planning separate from diagnostics, and any execution separate from planning.

These are design boundaries, not a module layout or a public API. Add code and interfaces as they become necessary. See the [threat model](threat-model.md) for corresponding security constraints.
