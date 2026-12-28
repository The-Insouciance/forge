# Release-candidate rehearsal

On GitHub, a maintainer can run **Actions → Release candidate → Run workflow**
on `main`, or run `gh workflow run release-candidate.yml --ref main`. The
workflow must already be on `main` to dispatch it. Ordinary CI runs core
archive verification on Linux and Windows without uploading archives by
default. The candidate workflow also runs the [Linux distribution matrix](#linux-distribution-matrix)
on the exact archive before upload. Local native Apple Silicon is preferred for
macOS evidence. This workflow creates no release, tag, or registry package.

Windows archives are built and verified but not uploaded by default. An Actions
artifact on this public repository is downloadable; select `upload_windows`
only after verifying the embedded runtime redistribution grant for the toolset
and SDK actually used. This option does not skip any build or test check.

Open the workflow run to see each job's source SHA, native target, verification,
and upload result. Download a successful target's artifact from the run's
**Artifacts** section, or run `gh run download RUN_ID --name ARTIFACT_NAME`.
Names include the target, source SHA, and run attempt. A successful job uploads
its files without waiting for the others. Track each intended target at the
same source SHA. Local evidence must name that SHA, the native target, host OS
version, and result. Queued, skipped, canceled, or failed jobs do not count;
macOS Intel remains unverified until a native run succeeds.

### Bounded observation

Reuse the run for the intended SHA instead of dispatching duplicates. Record
the run URL and take a job-level snapshot:

```sh
gh run view RUN_ID --json headSha,url,status,conclusion,jobs --jq '{headSha,url,status,conclusion,jobs:[.jobs[] | {name,status,conclusion}]}'
```

If work remains, check once more within five minutes of starting observation.
Do not use an unbounded watcher: job execution timeouts do not bound runner
allocation. At the cutoff, report queued or running targets as pending, list
failed or canceled targets separately, and stop observing without canceling
the run. An empty job list means no per-target evidence is available yet.
A later handoff can inspect the same run. Verify important missing
macOS ARM64 evidence locally at the same SHA. Only retry an affected hosted
job after a diagnosed transient problem has cleared; do not re-dispatch for
unavailable capacity. Runs for different source SHAs do not block one another
through workflow concurrency.

## Verify and try an archive

Each download contains `insouciance-forge-VERSION-TARGET.tar.gz` (macOS and
Linux) or `.zip` (Windows), alongside its `.sha256` file. From the download
directory, run `shasum -a 256 -c ARCHIVE.sha256` on macOS or
`sha256sum -c ARCHIVE.sha256` on Linux. On Windows, compare
`(Get-FileHash ARCHIVE.zip -Algorithm SHA256).Hash` with the digest in
`ARCHIVE.zip.sha256` (hex case does not matter). Match the exact filename, too.

Extract into an empty directory and run `./forge --version` (PowerShell:
`./forge.exe --version`) from there. You do not need Rust or Cargo to run
the binary on a compatible system. Using the explicit path avoids accidentally
running an installed Forge or Foundry executable. SHA-256 checks for changed
bytes; it does not authenticate the archive or the person who built it.
The archive's `BUILD-INFO.txt` records its source commit, target, Rust compiler
commit, executable SHA-256, and linkage inventory. Compare the full archive
SHA-256 with the trusted build log, not just an accompanying checksum. Record
the build/run URL and attempt (or local host and build log), source SHA, target,
archive name, archive SHA-256, executable SHA-256, test OS/image, and result.
Hosted archives also record their producing workflow run and attempt.

| OS | Canonical targets | Runtime policy |
| --- | --- | --- |
| Linux | `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` | ELF64 without `PT_INTERP` or `DT_NEEDED`; GNU remains a development target |
| Windows | `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` | PE32+ with static MSVC CRT; only reviewed Windows system DLL imports |
| macOS | `x86_64-apple-darwin`, `aarch64-apple-darwin` | Thin Mach-O; dynamic linkage only to macOS system libraries |

## Rehearse locally

From a clean, trusted checkout, use the pinned Rust toolchain, Python 3.11 or
newer, and the native build tools. On Linux install the matching Rust target
with `rustup target add <triple>` and have GNU `readelf` available. Rust supplies
the musl linker and runtime inputs. On Windows install native MSVC C++ tools
and the Windows SDK; the packager finds the toolset using `vswhere`. On macOS
use the Apple command-line tools and leave `MACOSX_DEPLOYMENT_TARGET` unset.

Run `python3 -B scripts/package_release.py --test` on Unix or
`python -B scripts/package_release.py --test` on Windows. On Apple Silicon,
`python3 -B scripts/check.py macos-arm64` also includes the development checks.
The packager requires a native Rust host, runs the release-profile suite with
`--test`, builds with the lockfile, and prints the source commit, linkage
inventory, and output paths. It checks exact archive entries and their checksum,
rejects a deliberately corrupted copy, and exercises the extracted binary with
an empty PATH. Unix smoke tests also confirm that both stdin modes reject a
pseudo-terminal. The verified archive and checksum are left in a fresh
temporary directory. Add `--loaderless` on Linux to run the extracted binary
and a fixture as an unprivileged user in a new chroot with no loader or shared
libraries; this requires passwordless `sudo` for `chroot` and is mandatory in CI.

## Linux distribution matrix

These are clean official container userspaces on native Linux GitHub runners;
they share the runner's kernel. No packages are installed in any container and
no emulation is configured or counted. These are not OS support minimums.

| Image | x64 | ARM64 |
| --- | --- | --- |
| Ubuntu `24.04` | Scheduled | Scheduled |
| Debian `13-slim` | Scheduled | Scheduled |
| Fedora `44` | Scheduled | Scheduled |
| Alpine `3.24` | Scheduled | Scheduled |
| Arch Linux `base` | Scheduled | Not scheduled |

On a matching native Linux host with Docker, GNU `readelf`, and Python 3.11+,
test a trusted prebuilt archive and its sidecar without Cargo:

```sh
python3 -B scripts/verify_distribution.py /path/to/ARCHIVE.tar.gz --source FULL_SOURCE_SHA
```

The verifier checks ELF64, machine type and absence of `PT_INTERP` and
`DT_NEEDED` on the extracted binary. It checks native runner, Docker server,
image and container architecture; then it checks that same binary's digest
inside the offline, unprivileged container before running the CLI with an empty
PATH. Record the distro version, kernel, image ID and pulled repository digest
printed for each row. Tags track updates; repeat a specific row with
`--image IMAGE@sha256:DIGEST` using the recorded repository digest. An
unavailable image or a failing probe is not a pass.

To opt a same-repo PR into expanded distribution verification, apply the
`distribution-compatibility` label before its next normal CI run. The two
non-required distribution jobs download the exact Linux archives from the
native jobs in that run. The Windows native jobs run the inbox-tool script
against their own verified ZIPs. No candidate is rebuilt and no Windows
artifacts are uploaded. A PR run may test a synthetic merge commit: use the
source SHA in the archive and log, not the PR head SHA, and do not promote
the PR archives. Retrying a distribution job can reuse an archive from an earlier
attempt of that run; use the producer attempt recorded in the archive.

## Clean Windows execution

Repeat on a stock native x64 Windows image and a stock native Windows on Arm
image (a same-architecture VM is fine). Record the image source and digest or
immutable snapshot ID, Windows edition/build and patch level. Start from a
fresh snapshot with no Rust, Visual Studio, Windows SDK or external Visual C++
Redistributable. Do not treat a hosted build runner with an empty PATH or a
machine cleaned by uninstalling software as a stock image. No host image is
provisioned by Forge. If none is available, record **unavailable** for that
architecture, not **passed**.

Transfer only the trusted Windows ZIP, checksum, and verifier into the guest,
in accordance with the Windows redistribution restriction above. With the
guest offline, run the script from native Windows PowerShell (64-bit):

```powershell
.\verify_windows_distribution.ps1 -Archive C:\path\ARCHIVE.zip -Source FULL_SOURCE_SHA -Architecture x64 -CleanImage 'OS image or snapshot identity'
```

If the stock guest has the default `Restricted` policy and the image owner
permits the test, start a native `powershell.exe -NoProfile -ExecutionPolicy RemoteSigned`
session for the locally transferred verifier. This [affects only that session
and its children](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/about/about_execution_policies?view=powershell-5.1#use-group-policy-to-manage-script-execution).
Do not override Group Policy or remove download markings to run the verifier;
if policy still blocks it, report a blocked test.

Use `-Architecture arm64` on the ARM64 guest. The script checks the machine and
PowerShell architecture, common tool and redist installation indicators, the
ZIP and executable SHA-256, PE32+ machine type, and extracted CLI behavior with
an empty PATH. The indicators are safeguards, not proof of the image's history.
Inbox Windows libraries are allowed; the candidate's reviewed import and
static CRT evidence comes from packaging that exact executable. The candidate
workflow and opted-in PR CI use the script without `-CleanImage` and label
the result as build-system smoke only.

## Local macOS ARM64 verification

On Apple Silicon, use a native shell and native Python 3.11+, with Apple's
command-line tools. Build the candidate once from a clean, trusted checkout
with `python3 -B scripts/package_release.py --test` or obtain the existing
candidate for the intended SHA. Verify its checksum and identify its source
and archive SHA-256 from the build log before extracting.

- For a locally built archive, extract it with `tar -xzf ARCHIVE.tar.gz -C EMPTY_DIRECTORY`.
- For a browser-downloaded archive, keep its quarantine. Expand it with Finder
  and Archive Utility in a fresh directory. If the download or extraction
  does not preserve quarantine, it is not evidence of quarantined execution.
  Do not clear attributes, re-sign, disable Gatekeeper or use an override.

```sh
python3 -B scripts/verify_distribution.py /path/to/ARCHIVE.tar.gz \
  --source FULL_SOURCE_SHA --binary /path/to/extracted/forge
```

The verifier compares the archive and extracted executable digests, checks the
thin ARM64 Mach-O, embedded minimum, system libraries and ad-hoc signature,
and records the host OS, quarantine state and `spctl` execution assessment
under the existing policy. If a quarantined executable is rejected it is not
launched. A local unquarantined CLI smoke pass and a rejected assessment are
both possible; neither proves notarization or a quarantined first launch.
For first-launch evidence, use a fresh browser download on an unmodified Mac,
keep quarantine through normal extraction, record the actual launch outcome
without overriding a block, and report it separately from the assessment.

## Materials and release limits

The release build's Cargo JSON lists the actual compiled package IDs, including
build units; locked, target-filtered Cargo metadata locates their source
directories. The packager requires the reviewed license/notice files from
those exact crate versions, not text inferred from SPDX identifiers or a sweep
of the whole lockfile. It also includes Forge's LICENSE and the pinned Rust
toolchain's standard-library copyright report and shipped license texts. Review
the file inventory when the lockfile or toolchain changes.

**Linux.** The packager uses Rust 1.101.0's self-contained Linux musl inputs,
not the system glibc or a shared GCC runtime. Rust's [distribution build sources](https://github.com/rust-lang/rust/tree/1.101.0/src/ci/docker)
use musl 1.2.5 with downstream fixes. The archive includes the full musl
`COPYRIGHT` from the [musl 1.2.5 source release](https://www.musl-libc.org/releases/musl-1.2.5.tar.gz)
(MIT and component notices), Rust's standard-library materials, and the license
files from the matching [LLVM libunwind](https://github.com/rust-lang/llvm-project/blob/92e03afdfa564c44fe05fac9cc43180df9a9859d/libunwind/LICENSE.TXT)
and [compiler builtins](https://github.com/rust-lang/rust/blob/1.101.0/library/compiler-builtins/LICENSE.txt)
sources. The bundled GCC 9.4.0 `crtbegin`/`crtend` startup objects come from
`crtstuff.c`; the archive identifies these inputs and includes the GPL v3 text
and GCC Runtime Library Exception 3.1. Re-audit the inputs and these notices
on pin changes.

**Windows.** `dumpbin /HEADERS` and `/DEPENDENTS` check the machine and both import
tables; the PE delay-import directory is checked against the reported delay
imports. A linker map checks that `libcmt`, `libvcruntime`, and `libucrt` supplied
objects. The first two come from the selected Visual Studio toolset; the last
comes from the UCRT library directory of the Windows SDK. The archive records
the actual edition, toolset, SDK, UCRT version, and hashes of the selected CRT
libraries. No separate VC Redistributable, SDK file or system DLL is bundled.
Microsoft documents these [static CRT
libraries](https://learn.microsoft.com/en-us/cpp/c-runtime-library/crt-library-features).
For public redistribution, apply the [license terms](https://visualstudio.microsoft.com/license-terms/)
and Distributable Code/REDIST lists for the exact Visual Studio installation
and SDK used, including terms for object code embedded in the executable.
The Mission 006B Windows runners selected Visual Studio Enterprise 18.0
(Visual Studio 2026), MSVC 14.52.37025 and Windows SDK 10.0.26100.0. The public
[Visual Studio 2026 REDIST list](https://learn.microsoft.com/en-us/visualstudio/releases/2026/redistribution)
does not name the three static `.lib` files; it neither establishes rights to
the embedded objects nor rules out a separate grant. Verify the applicable
installed terms and lists for both the toolset and SDK before distributing the
Windows executable. Static linkage only resolves the loader dependency; it
does not establish redistribution rights. Rebuild to pick up CRT fixes.

Mission 005E's `fs_at` 0.2.1 attribution record is carried forward unchanged:
the exact crate declares Apache-2.0 and names Robert Collins, but neither the
crate nor the matching upstream tree supplies a standalone license or NOTICE.
The archive carries Apache-2.0 text and the source/attribution note. No `fs_at`
version, features, or source changed; keep the existing record for release
review rather than treating the Microsoft CRT change as new upstream evidence.

**macOS.** [Rust's compiler floors](https://doc.rust-lang.org/1.101.0/rustc/platform-support/apple-darwin.html)
are 10.12 on Intel and 11.0 on Apple Silicon. These are not support promises.
The verifier compares the compiler target to the actual `LC_BUILD_VERSION` or
legacy `LC_VERSION_MIN_MACOSX` minimum, checks the architecture and system
libraries, and records the OS version that ran the rehearsal. An Apple Silicon
linker ad-hoc signature is verified; it is not a Developer ID signature or
notarization. An unsigned Intel candidate is permitted. Only native rehearsals
are execution evidence; neither cross-builds nor Rosetta establish Intel support.

Rehearsals cover the tested host versions, not all OS releases, distributions,
or hardware. No stable OS support floor, installer, or update/removal behavior
is advertised by this workflow. See [distribution design](distribution.md) for
future channel and installation decisions.
