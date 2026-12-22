# Architecture

Forge is one Rust package, `insouciance-forge`, with a `forge` binary and no external dependencies. The CLI handles OS-native arguments, formats human-readable results, and sets exit statuses. The discovery module resolves the selected root and returns structured observations from a fixed set of direct metadata lookups. An observation distinguishes a regular file from an absent, skipped, or unavailable marker. Discovery neither reads manifests nor formats output.

As diagnostics are introduced, keep these responsibilities separate:

- **CLI:** Interpret arguments, present results, and choose exit statuses.
- **Repository discovery:** Identify candidate ecosystems from the [fixed marker set](specification.md#project-discovery). Finding a marker does not validate project configuration or authorize reading or executing it.
- **Requirement interpretation:** Read supported inputs as data and retain the source and certainty of each requirement.
- **Local environment inspection:** Collect relevant observations using narrow platform interfaces, reporting missing or inaccessible data explicitly.
- **Diagnostic evaluation:** Compare requirements with observations without performing I/O. Feed it synthetic or recorded, sanitized observations in tests so evaluation does not depend on the machine's installed tools.
- **Future remediation and platform adapters:** Keep OS-specific observations behind focused adapters. Keep any later remediation planning separate from diagnostics, and any execution separate from planning.

These are design boundaries, not a module layout or a public API. Add code and interfaces as they become necessary. See the [threat model](threat-model.md) for corresponding security constraints.
