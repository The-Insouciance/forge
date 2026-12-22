# Architecture

Forge starts as one modular Rust package, `insouciance-forge`, with a `forge` binary. The current binary handles arguments and help/version presentation using the standard library. No other layer has been implemented.

As diagnostics are introduced, keep these responsibilities separate:

- **CLI:** Interpret arguments, present results, and choose exit statuses.
- **Repository discovery:** Locate candidate project files within the inspection boundary. Finding a file does not authorize executing it or reading beyond that boundary.
- **Requirement interpretation:** Read supported inputs as data and retain the source and certainty of each requirement.
- **Local environment inspection:** Collect relevant observations using narrow platform interfaces, reporting missing or inaccessible data explicitly.
- **Diagnostic evaluation:** Compare requirements with observations without performing I/O. Feed it synthetic or recorded, sanitized observations in tests so evaluation does not depend on the machine's installed tools.
- **Future remediation and platform adapters:** Keep OS-specific observations behind focused adapters. Keep any later remediation planning separate from diagnostics, and any execution separate from planning.

These are design boundaries, not a module layout or a public API. Add code and interfaces as they become necessary. See the [threat model](threat-model.md) for corresponding security constraints.
