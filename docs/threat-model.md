# Threat model

## Current CLI and project discovery

Forge reads OS-native arguments without echoing rejected inputs. It does not collect environment data, search `PATH`, execute tools or repository code, write files, or make application network requests. First-party Rust forbids unsafe code.

`forge inspect` canonicalizes the selected directory (or the current directory by default) and validates that the result is a directory. Root symlinks and other aliases resolved by the OS are allowed: the directory they resolve to is the inspection root. Forge performs only the six [direct marker lookups](specification.md#project-discovery). It does not enumerate directories, search parents or siblings, descend into subdirectories, or open marker contents.

Forge uses [`symlink_metadata`](https://doc.rust-lang.org/stable/std/fs/fn.symlink_metadata.html) so it does not follow the final marker symlink. On Windows it also checks [the reparse-point attribute](https://learn.microsoft.com/en-us/windows/win32/fileio/file-attribute-constants) via [`MetadataExt`](https://doc.rust-lang.org/stable/std/os/windows/fs/trait.MetadataExt.html), since a reparse point need not be a symlink. Only regular, non-reparse files count as evidence. Permission and other metadata errors are not counted as absences. Reports use fixed marker names and error categories, not user paths or raw filesystem errors.

This is bounded metadata discovery, not filesystem confinement. The canonical pathname can change between validation and lookup, for example if an ancestor or the root directory is replaced. Forge does not pin the directory with a handle, detect all platform redirection mechanisms, or guarantee a consistent snapshot. The OS can service metadata lookups on a network-backed filesystem if the selected path resolves there.

## Cargo manifest input

`forge requirements` shares the root alias policy but does not use discovery to decide what to open. It looks up only the fixed `Cargo.toml` name in that root. No manifest field supplies a path to open. The reader checks the final entry before requesting content access, then validates the opened object before reading. All opens are read-only or metadata-only.

- On Unix, the content open uses `O_NOFOLLOW`, `O_NONBLOCK`, and `O_NOCTTY`. Forge requires a regular file from descriptor metadata, even if the pathname precheck already found one. A FIFO substituted during open cannot make Forge wait for a writer on ordinary supported Unix filesystems.
- On Windows, the manifest opens use [`FILE_FLAG_OPEN_REPARSE_POINT`](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew) and [anonymous security QoS](https://doc.rust-lang.org/std/os/windows/fs/trait.OpenOptionsExt.html#tymethod.security_qos_flags) to avoid local pipe impersonation. The precheck permits directory handles without requesting data access. The content open does not request backup semantics. Forge requires a [disk handle](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getfiletype) with regular-file metadata and no reparse attribute, not just a successful open.

Forge rejects manifests over 1 MiB, including content that grows beyond an initially acceptable size. It reads one extra byte at most to detect overflow and does not parse a partial prefix. It validates UTF-8 and uses the TOML parser's lexer and guarded grammar events to cap parsing at 65,536 lexical tokens (including end-of-input) and a conservative depth budget of 32. That budget counts keys and nested values together, allowing two levels per header segment for arrays of tables, before building a tree. The parser also has its own separate nesting and key-path guards. Errors expose only fixed categories, not raw paths, source excerpts, or operating system messages.

These checks do not pin the root or its ancestors, detect hard links or all filesystem redirection, or make contents immutable. Concurrent replacement can cause a lookup or open to fail, and a concurrent writer can produce a mixed read. Device or filesystem code can run at open time before a new handle can be classified. Some virtual filesystems label generated content as regular; the reader cannot distinguish those files from ordinary disk files using metadata. Reads may update access times. Network-backed, offline, stalled, and special storage can still block metadata or reads; there is no filesystem deadline or containment guarantee.

## Requirements for diagnostics

| Boundary | Required behavior |
| --- | --- |
| Repository files and configuration | Treat manifests as hostile data. Bound reads and parsing work, including for unexpectedly large inputs. Never evaluate a build file or run a script to interpret requirements. Report inaccessible or unsupported inputs without turning guesses into facts. |
| Filesystem discovery | Define the inspection root and symlink policy before expanding discovery. Any future traversal needs a design that handles cycles and path substitution. Reading data can expose secrets or touch special files; read-only intent is not a safety check. |
| Executable lookup and subprocesses | Do not trust repository-local tools or entries on `PATH`. If executing a local tool is later justified, review executable resolution, the working directory, environment, timeouts, and output limits. Pass arguments directly rather than constructing shell commands. Even `--version` executes the selected binary. |
| Environment and output | Collect only relevant variables and do not forward credentials by default. Do not dump full environments or raw manifests. Redact credentials and other sensitive values from human-readable and machine-readable output, including errors. |
| Dependencies, CI, and releases | Review dependencies and build-time code before adding them. Keep CI permissions narrow and pin actions to reviewed upstream revisions. Future releases must be verifiable; check for executable collisions without overwriting unrelated files or silently changing lookup precedence. |
| Privilege | Diagnostics do not request elevated privileges or modify the environment. Any later remediation must expose what it would change and require explicit authorization. Keep privilege escalation and execution outside diagnostics and subject them to separate review. |
