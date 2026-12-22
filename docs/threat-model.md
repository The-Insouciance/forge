# Threat model

## Current foundation

The binary reads OS-native arguments, emits fixed help, version, or error text, and exits. It does not echo rejected arguments, inspect the filesystem or environment, resolve executables, launch subprocesses, or use the network. First-party Rust forbids unsafe code, and there are no external application dependencies. These constraints keep the current input surface small; they do not protect future diagnostic features automatically.

## Requirements for diagnostics

| Boundary | Required behavior |
| --- | --- |
| Repository files and configuration | Treat manifests as hostile data. Bound reads and parsing work, including for unexpectedly large inputs. Never evaluate a build file or run a script to interpret requirements. Report inaccessible or unsupported inputs without turning guesses into facts. |
| Filesystem discovery | Define the inspection root and symlink policy before traversing. Handle cycles and substituted paths without escaping the allowed scope. Prefer explicit, bounded discovery to an unrestricted recursive search. Reading data can still expose secrets or touch special files; read-only intent is not a safety check. |
| Executable lookup and subprocesses | Do not trust repository-local tools or entries on `PATH`. If executing a local tool is later justified, review executable resolution, the working directory, environment, timeouts, and output limits. Pass arguments directly rather than constructing shell commands. Even `--version` executes the selected binary. |
| Environment and output | Collect only relevant variables and do not forward credentials by default. Do not dump full environments or raw manifests. Redact credentials and other sensitive values from human-readable and machine-readable output, including errors. |
| Dependencies, CI, and releases | Review dependencies and build-time code before adding them. Keep CI permissions narrow and pin actions to reviewed upstream revisions. Future releases must be verifiable; check for executable collisions without overwriting unrelated files or silently changing lookup precedence. |
| Privilege | Diagnostics do not request elevated privileges or modify the environment. Any later remediation must expose what it would change and require explicit authorization. Keep privilege escalation and execution outside diagnostics and subject them to separate review. |
