# Forge specification

Forge will diagnose whether a local development environment meets a project's requirements. The current CLI implements help, version, bounded project discovery, interpretation of explicit Rust, Gradle, and CMake declarations, and version comparisons. Forge checks declared Rust and CMake minimums, Gradle Wrapper distribution pins, and Gradle daemon JVM language versions against versions you supply. It does not inspect the installed environment.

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

## Declared requirements

`forge requirements [DIRECTORY]` uses the same OS-native directory arguments and root alias policy as `inspect`. It defaults to the current directory, accepts `-- DIRECTORY` for paths beginning with a hyphen, and supports `-h` and `--help`. Unlike `inspect`, it reads contents, but only from regular, non-reparse files at these fixed paths relative to the selected root:

| File | Field |
| --- | --- |
| `Cargo.toml` | `[package].rust-version` |
| `gradle/wrapper/gradle-wrapper.properties` | `distributionUrl` |
| `gradle/gradle-daemon-jvm.properties` | `toolchainVersion` |
| `CMakeLists.txt` | Leading `cmake_minimum_required(VERSION)` |

Forge does not enumerate directories or follow links or reparse points beneath the selected root. Each file is capped at 1 MiB; the total content read cannot exceed four times 1 MiB plus one overflow-detection byte per file. A file detected as oversized is not interpreted, even if its prefix looks valid. See the [threat model](threat-model.md#requirement-inputs) for details.

Declarations appear on stdout in Cargo, Gradle wrapper, Gradle daemon JVM, and CMake order, followed by any notes in the same order. Errors use fixed file names and categories on stderr. A source error does not suppress another source's result. Missing optional Gradle and CMake files are silent; if any non-Cargo source is present or inaccessible, the legacy missing-Cargo note is omitted. Rust-only projects and directories with no supported configuration keep the previous report. When there is only a failure and nothing to report, stdout is empty.

| Exit status | Meaning |
| --- | --- |
| `0` | Interpretation completed, including absent optional data, an unsupported declaration, or a skipped Cargo file type. |
| `1` | The root or a relevant input could not be accessed, a non-Cargo source or intermediate entry had an unsupported file type, relevant data was malformed, a resource limit was exceeded, or output failed. |
| `2` | Invalid command-line usage. |

No absence, supported declaration, or skipped result is evidence that a requirement is satisfied.

### Rust requirements

Forge interprets the [Cargo `[package].rust-version` field](https://doc.rust-lang.org/cargo/reference/rust-version.html) as a declared minimum supported compiler version. It accepts a TOML string with one to three dot-separated ASCII decimal components without leading zeroes, each in the range of an unsigned 64-bit integer. The report fills omitted minor and patch components with zero. Operators, wildcards, prerelease identifiers and build metadata are not part of the bare form. A non-bare declaration is reported as unsupported only if the whole value passes the compatibility rules of the pinned Cargo version. Malformed values are errors, even if they start with a valid number.

The report identifies the field and file without printing arbitrary manifest values. Workspace inheritance is recognized but not resolved. A virtual workspace has no package of its own; `[workspace.package]` is not a requirement for all members. Forge does not search parent directories, inspect workspace members, infer a minimum from an edition, or read `rust-toolchain` or `rust-toolchain.toml`. A selected toolchain and a minimum supported compiler are different declarations. Forge does not validate the full Cargo schema or determine whether a package is buildable.

The manifest must be UTF-8; a leading UTF-8 BOM and CRLF are supported. TOML parsing also limits lexical tokens and structural depth. A file that disappears after a successful metadata lookup is reported as inaccessible rather than silently counted as missing.

### Gradle properties

Both files use Java [`Properties.load(InputStream)`](https://docs.oracle.com/en/java/javase/25/docs/api/java.base/java/util/Properties.html#load(java.io.InputStream)) byte semantics, as used by the [Gradle wrapper](https://github.com/gradle/gradle/blob/f75148de31d34246622a30aa0475f2e57d4bb047/platforms/entry-points/wrapper-shared/src/main/java/org/gradle/wrapper/WrapperExecutor.java) and [daemon configuration loader](https://github.com/gradle/gradle/blob/f75148de31d34246622a30aa0475f2e57d4bb047/platforms/core-runtime/launcher/src/main/java/org/gradle/launcher/cli/converter/LayoutToPropertiesConverter.java). Bytes are ISO-8859-1; there is no UTF-8/UTF-16 detection, BOM stripping, or XML loading. The parser handles comments, blank lines, CR/LF/CRLF, separators (`=`, `:`, space, tab, form feed), escaped characters, `\u` followed by four hexadecimal digits, and logical line continuations. The last occurrence of a decoded key replaces earlier ones. A malformed Unicode escape in any property invalidates the file; escapes in comments are not interpreted. Forge rejects backslash-only lines (after leading whitespace) at the start of a logical line: [older JDKs](https://github.com/openjdk/jdk8u/blob/master/jdk/src/share/classes/java/util/Properties.java#L409-L515) can disagree about which subsequent lines are continuations. Only the relevant field is retained. Logical line length, storage, and parsing work are bounded by the file size limit.

**Distribution.** Forge recognizes only the complete decoded forms `https://services.gradle.org/distributions/gradle-VERSION-bin.zip` and `https://services.gradle.org/distributions/gradle-VERSION-all.zip`. Each version component is an ASCII decimal integer from `0` to `2147483647`, without leading zeros. Before Gradle 9, Forge recognizes two or three components; beginning with Gradle 9, [Gradle documents three components](https://docs.gradle.org/current/userguide/gradle_wrapper.html). Forge reports the given number of components. Custom mirrors, local references, alternate URL spellings, aliases, and recognized prerelease or snapshot forms do not produce a version. Unsupported references are not fully URI-validated; malformed data in the recognized URL form is an error. Forge does not verify the distribution's existence, authenticity, checksum, or wrapper integrity, and it never contacts the URL. This is a wrapper distribution selection, not a requirement for an installed `gradle` command.

**Daemon JVM.** Forge recognizes a bare decimal `toolchainVersion` in `1..=2147483647`, with no leading zeros. It reports an explicit JVM language version, not a minimum. The [Gradle daemon accessor](https://github.com/gradle/gradle/blob/f75148de31d34246622a30aa0475f2e57d4bb047/platforms/core-runtime/build-configuration/src/main/java/org/gradle/internal/buildconfiguration/tasks/DaemonJvmPropertiesAccessor.java) also accepts broader Java runtime version strings; Forge reports recognized dotted, legacy, and qualified forms as unsupported without extracting a major. The effective criteria can depend on the Gradle release and other configuration, such as vendor, implementation, or native-image support. Forge neither interprets these criteria nor opens toolchain download URLs.

Selecting a Gradle distribution does not select the launcher JVM, and selecting a daemon language version does not select a [Java compilation toolchain](https://docs.gradle.org/current/userguide/toolchains.html) or set source/target compatibility. Forge does not infer Java version ranges from a Gradle release, read `JAVA_HOME`, check installed tools, determine build compatibility, interpret Gradle build scripts, or resolve and download Java installations.

### CMake requirements

Forge recognizes the documented [`cmake_minimum_required` form](https://cmake.org/cmake/help/latest/command/cmake_minimum_required.html) only as the first command in the selected root's `CMakeLists.txt`:

```cmake
cmake_minimum_required(VERSION 3.20...4.0 FATAL_ERROR)
```

The command name is case-insensitive; `VERSION` and optional `FATAL_ERROR` are case-sensitive. Arguments can be bare or ordinary double-quoted literals. A version has two to four dot-separated ASCII decimal components, each in `0..=4294967295`. Forge checks the complete token, compares range endpoints with omitted components treated as zero, and reports the supplied component count without leading zeroes. It does not emulate CMake's permissive numeric parsing or version-dependent handling of extra arguments.

Forge reports `CMake >= 3.20` with source `CMakeLists.txt cmake_minimum_required(VERSION)`. If supplied, `4.0` appears separately as the **declared policy compatibility version**, not as another runtime requirement or a maximum usable CMake version. Forge does not compute effective policy settings or compare against an installed CMake. The minimum does not prove that the project is valid, buildable, or compatible with every later release.

The file must be NUL-free UTF-8; one initial UTF-8 BOM is accepted. The [lexical subset](https://cmake.org/cmake/help/v4.3/manual/cmake-language.7.html#syntax) accepts spaces, tabs, LF and CRLF, blank lines, line comments, and bracket comments with matching delimiters. A command must start on a new line after a leading bracket comment. Only horizontal whitespace may separate the name from `(`. Arguments can span lines and must be separated by whitespace; an intervening bracket comment does not replace the required whitespace before the next argument. The closing `)` must be followed only by spaces or tabs and an optional line comment up to a newline or EOF. Beyond that boundary Forge checks text encoding and size, not script syntax.

Empty and comment-only inputs have no declaration. A different leading command, variable or environment references, list expansion, escapes, bracket arguments, legacy embedded quotes, nested arguments, and trailing bracket comments do not produce a declaration. Forge stops at unsupported syntax rather than evaluating it or looking for a later call. Declarations inside conditions, functions, or macros are not inspected. Malformed supported syntax (including unterminated leading bracket comments or literal invocations) is an error; unsupported syntax is not validated further.

Forge never runs CMake or follows `include()` or `add_subdirectory()`. It does not read modules, caches, presets, toolchain files, or nested projects. It does not interpret `CMAKE_C_STANDARD`, [`CMAKE_CXX_STANDARD`](https://cmake.org/cmake/help/latest/variable/CMAKE_CXX_STANDARD.html), [`CXX_STANDARD_REQUIRED`](https://cmake.org/cmake/help/latest/prop_tgt/CXX_STANDARD_REQUIRED.html), compile features, compiler variables, or generators. Neither these settings nor `project(... LANGUAGES C CXX)` establish a compiler version in the report. Compiler availability and capability checks are outside this feature.

## Rust version diagnostic

`forge doctor --rustc-version VERSION [DIRECTORY]` and `forge doctor --rustc-version-stdin [DIRECTORY]` compare a version you supply with the minimum declared in the selected root's `Cargo.toml`. Choose exactly one version source. As with `requirements`, the directory defaults to the current directory and paths are OS-native. Use `-- DIRECTORY` after the version option (and its value, if any) for a path beginning with a hyphen. `forge doctor -h` and `forge doctor --help` print usage. Duplicate or mixed flags and extra arguments are rejected before reading stdin or opening the project. Help, the explicit version option, and other commands do not read stdin.

`VERSION` must have exactly three dot-separated ASCII decimal components with no leading zeroes except zero itself. Each component must fit in an unsigned 64-bit integer, and the entire argument is limited to 62 bytes. Prefixes, signs, whitespace, prerelease and build suffixes, non-Unicode values, duplicate options, and extra arguments are usage errors. Rejected values are not echoed.

Stdin accepts one ASCII record in this subset of [non-verbose `rustc --version`](https://doc.rust-lang.org/stable/rustc/command-line-arguments.html#-v--version-print-a-version) output. The brackets below indicate optional parts, not literal brackets:

```text
rustc VERSION[SUFFIX][ (HASH DATE)]
```

- Separators are single ASCII spaces. `VERSION` follows the same numeric rules as the explicit argument. A record with no suffix supplies a stable version for comparison.
- The recognized suffixes are `-nightly`, `-dev`, `-beta`, and `-beta.N`. `N` is an unsigned 32-bit ASCII decimal with no leading zeroes except zero itself. These channels do not produce a comparison. Forge does not treat the numeric part of a prerelease as stable.
- If present, `HASH` must be 9–40 lowercase hexadecimal digits, and `DATE` must be a valid Gregorian date written `YYYY-MM-DD` with a year from 0001 to 9999. Forge does not verify or report this metadata.
- End with LF, CRLF, or EOF immediately after the complete record. The limit is 140 bytes including any line ending; Forge checks at most one extra byte for overflow. A terminal is a usage error. For redirected input, Forge waits for EOF to rule out trailing data unless the input exceeds the limit. A pipe whose writer never closes can block; there is no timeout.
- Bare versions, other suffixes, build metadata, custom descriptions, leading or trailing whitespace, NUL, invalid encoding, multiple lines (including verbose output), and extra text are input errors. A custom compiler or a recording can still emit text that matches the grammar; the format does not establish provenance.

The diagnostic uses the same bounded reader and [Cargo interpretation](#rust-requirements) as `requirements`, including normalization of omitted manifest components to zero. It reads only `Cargo.toml`, not Gradle or CMake inputs. It compares stable components numerically in major, minor, patch order. The report identifies the declared minimum, its file and field, and the version source. Forge does not detect or verify a compiler, and meeting the minimum does not establish buildability or full project compatibility.

If the manifest is missing, has no declared minimum, is a virtual workspace, inherits the minimum, uses unsupported syntax, or was skipped, the report explains why no comparison could be made. Invalid or inaccessible data and resource failures are errors, not unknown results. Normal results go to stdout; errors go to stderr without raw input or user paths. Output failure takes precedence over a normal result.

| Exit status | Meaning |
| --- | --- |
| `0` | The supplied stable version meets the declared Rust minimum. |
| `1` | Malformed, oversized or unreadable stdin, project input failure, or output failure. |
| `2` | Invalid command-line usage or terminal stdin in stdin mode. |
| `3` | The supplied stable version is below the declared Rust minimum. |
| `4` | No definitive comparison is possible without an input failure, including for a recognized but unsupported compiler channel. |

## Gradle distribution version diagnostic

`forge doctor --gradle-distribution-version VERSION [DIRECTORY]` checks whether the Gradle Wrapper declares the distribution version you expect. The directory defaults to the current directory and accepts OS-native paths. Use `forge doctor --gradle-distribution-version VERSION -- DIRECTORY` for a path beginning with a hyphen. Choose exactly one version option. Invalid versions, duplicate or mixed options, and extra arguments are rejected before opening the project. This mode never reads stdin.

`VERSION` is a bare stable version, at most 32 ASCII bytes. Use two or three dot-separated components before Gradle 9, and exactly three from Gradle 9 onward. Each component is in `0..=2147483647`, without leading zeros. URLs, aliases, prefixes, signs, whitespace, suffixes, and non-ASCII digits are not accepted.

Forge reads only `gradle/wrapper/gradle-wrapper.properties` under the selected root. It uses the same handle-relative reader, 1 MiB limit, and [Java properties and distribution interpretation](#gradle-properties) as `requirements`. The report identifies the expected version, the declared version when recognized, and the source file and `distributionUrl` field. The comparison preserves the supplied component count: `8.14` and `8.14.0` differ. The `-bin` and `-all` archives select the same version for this check. A match does not verify an installed version, artifact integrity, wrapper execution, JVM compatibility, or buildability.

A missing file or field or an unsupported declaration yields an explanation without a comparison. Malformed, oversized, or inaccessible input, an unsupported final file type, and a non-traversable parent are failures. Reports go to stdout and errors to stderr without rejected arguments, raw URLs, file contents, or user paths. Output failure overrides a normal result.

| Exit status | Meaning |
| --- | --- |
| `0` | The declared version matches the expected pin exactly. |
| `1` | Project input or output failure. |
| `2` | Invalid command-line usage. |
| `3` | The supported declared version differs from the expected pin. |
| `4` | No supported distribution version was declared, without an input failure. |

## Gradle daemon JVM version diagnostic

`forge doctor --gradle-daemon-jvm-version VERSION [DIRECTORY]` compares a Java language version you supply with `toolchainVersion` in `gradle/gradle-daemon-jvm.properties`. The directory defaults to the current directory and accepts OS-native paths. Use `forge doctor --gradle-daemon-jvm-version VERSION -- DIRECTORY` for a path beginning with a hyphen.

`VERSION` must be 1 to 10 ASCII decimal digits representing an integer in `1..=2147483647`, with no leading zeros. Zero, signs, whitespace, dotted or legacy runtime versions, suffixes, overflow, and non-Unicode values are usage errors. Select exactly one version option; duplicate or mixed options and extra arguments are rejected before opening the project or reading any stdin. This mode never reads stdin.

Forge reads only the selected root's daemon JVM properties file, using the same 1 MiB bound, handle-relative reader, and [Java properties interpretation](#gradle-properties) as `requirements`. It does not look for other configuration files or search parent directories. The report identifies the supplied and declared language versions and the source file and field. It compares the numbers for exact equality: both 16 and 21 differ from a declaration of 17. A match does not show that Java is installed or active, that it can launch Gradle or compile the project, or that it satisfies other daemon criteria.

A missing file or field, or a recognized but unsupported declaration, yields an explanation without a definitive comparison. Malformed, oversized or inaccessible input, an unsupported final file type, and a non-traversable intermediate entry are failures, not unknown results. Reports go to stdout and errors to stderr without rejected input, raw property values or user paths. Output failure overrides a normal outcome.

| Exit status | Meaning |
| --- | --- |
| `0` | The supplied language version equals the declared one. |
| `1` | Project input or output failure. |
| `2` | Invalid command-line usage. |
| `3` | The supplied language version differs from the declared one, whether lower or higher. |
| `4` | No definitive comparison is possible without an input failure. |

## CMake version diagnostic

`forge doctor --cmake-version VERSION [DIRECTORY]` and `forge doctor --cmake-version-stdin [DIRECTORY]` compare a CMake version you supply with the declared minimum in the selected root's `CMakeLists.txt`. The directory defaults to the current directory and accepts OS-native paths. Use `-- DIRECTORY` after the version option (and its value, if any) for a path beginning with a hyphen. Choose exactly one version source. Duplicate or mixed options, invalid version arguments, and extra arguments are rejected before opening the project or reading any stdin. Only the stdin option reads stdin.

`VERSION` must have two to four dot-separated ASCII decimal components, each in `0..=4294967295`, with no leading zeros except zero itself and at most 43 bytes total. Empty components, signs, whitespace, prefixes, suffixes, ranges, overflow, and non-Unicode values are usage errors. This is a narrow numeric argument format, not a parser for all [CMake release and development version strings](https://cmake.org/cmake/help/latest/variable/CMAKE_VERSION.html). The argument rules do not change which declarations Forge accepts in project files.

The [Kitware manual](https://cmake.org/cmake/help/v4.2/manual/cmake.1.html#cmdoption-cmake-version) describes the plain `cmake --version` banner; [upstream's banner writer](https://github.com/Kitware/CMake/blob/v4.2.0/Source/cmDocumentation.cxx#L76-L86) emits the version line, a blank line, and the Kitware footer. Forge also accepts the first line alone as a shorthand. The exact grammar is below; square brackets denote optional parts:

```text
record = "cmake version " MAJOR "." MINOR "." PATCH [EOL EOL footer] [EOL] EOF
footer = "CMake suite maintained and supported by Kitware (kitware.com/cmake)."
EOL    = LF or CRLF, at each line ending
```

All literals are exact ASCII. The three components use the same canonical unsigned decimal rules as the explicit argument, with the additional requirement that `PATCH` be less than `20000000`. This is Kitware's [modern release-form patch range](https://cmake.org/cmake/help/latest/variable/CMAKE_VERSION.html); Forge rejects release candidates, development dates, vendor suffixes, and historical four-component banners in stdin mode. Extra whitespace, unrelated footer text, repeated records, bare CR, NUL, invalid encoding, trailing data, verbose output, and JSON are input errors.

Forge rejects terminal stdin and validates redirected input before opening the project. The entire record is limited to 256 bytes including line endings; Forge reads at most one extra byte to detect overflow, without read-ahead. It waits for EOF unless the input exceeds the limit, so a stalled pipe can block. The caller supplies text: a valid record does not prove what is installed or whether the producer succeeded.

Forge uses the same handle-relative reader, 1 MiB size limit, and [leading declaration interpreter](#cmake-requirements) as `requirements` and opens no other project file. It compares the four components in order, treating omitted ones as zero: `3.20`, `3.20.0`, and `3.20.0.0` compare equally. The report identifies the supplied version (including when it comes from stdin), the declared minimum, and its source file and field. It shows the declared policy compatibility version separately when present. For `3.20...4.0`, `4.1.0` meets the minimum because `3.20` is the only runtime threshold. Forge does not search for or run CMake or any other tool, evaluate effective policies, or determine whether configuration or compilation will succeed.

A missing file, no declaration, or unsupported leading syntax yields an explanation without a definitive comparison. Forge does not look for another declaration after unsupported syntax. A malformed declaration (including a reversed range), invalid text, oversized or inaccessible file, or unsupported file type is a failure. Reports go to stdout, and errors go to stderr without rejected arguments, raw stdin or project text, user paths, or system error text. Output failure takes precedence over a normal result.

| Exit status | Meaning |
| --- | --- |
| `0` | The supplied version meets or exceeds the declared CMake minimum. |
| `1` | Malformed, oversized or unreadable stdin, project input failure, or output failure. |
| `2` | Invalid command-line usage or terminal stdin in stdin mode. |
| `3` | The supplied version is below the declared CMake minimum. |
| `4` | No supported CMake minimum can be established without an input failure. |

## Diagnostic boundaries

- Diagnostics must be read-only and work without mandatory accounts, telemetry, or network access. Package installation and environment mutation are outside the MVP.
- Repository contents, including the future `forge.toml` project configuration, are untrusted data. Forge must not automatically execute repository scripts or build configurations.
- Diagnostics must distinguish declared requirements from inferred ones. Ambiguous, unavailable, or unverified data must be reported as such, not turned into a definite requirement or conclusion.
- Diagnostic output is currently human-readable. Machine-readable output, remediation planning, and remediation execution are future capabilities. Remediation planning and execution each require separate review. A GUI is outside the initial scope.

## Distribution goals

The six native candidate targets are `aarch64-apple-darwin` and `x86_64-apple-darwin` (thin, with macOS system libraries), `aarch64-pc-windows-msvc` and `x86_64-pc-windows-msvc` (static CRT, with Windows system imports), and `aarch64-unknown-linux-musl` and `x86_64-unknown-linux-musl` (fully static). Linux GNU builds remain supported for development. [Release verification](release-candidates.md) checks the resulting binaries; neither the compiler target nor a successful build establishes a minimum supported OS version.

The goal is verifiable precompiled executables available by command name without Rust or Cargo, with clear installation, update, and removal procedures. Homebrew, WinGet, AUR, and Fedora-compatible distribution are future work; there are no installers or published release packages. Maintainers can [rehearse unpublished release candidates](release-candidates.md).

Foundry also installs a `forge` executable. A single `PATH` search cannot select both executables unambiguously by the same name. Future installers must detect and explain conflicts rather than silently overwriting another binary, changing `PATH` precedence, or removing another application's files. Use organization-specific package identifiers where necessary; Homebrew and Arch already use `forge` for ArrayFire's unrelated visualization library. A distinct package identifier does not resolve an executable collision. See the [distribution design](distribution.md) for channel and command alias recommendations.
