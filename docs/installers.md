# Direct installation

The direct installers consume the same precompiled native archives as the
[release-candidate workflow](release-candidates.md). They never build Forge,
require Rust, run the archive's executable, elevate privileges, or modify
`PATH`. There are no published Forge releases yet. Use the offline procedure
with a trusted, redistribution-cleared archive, or an archive you built
locally. Do not pipe a remote installer into a shell; use the installer files
from a trusted checkout or trusted distribution.

## Prerequisites and targets

- **Linux and macOS:** a POSIX shell and Python 3.11+ (standard library only).
  Keep `installers/install.sh` and `installers/install-unix.py` together.
  Linux selects x86-64 or ARM64 musl; macOS selects x86-64 or ARM64, including
  native ARM64 when the shell is running under Rosetta. Intel macOS remains
  unverified, not an advertised support target.
- **Windows:** PowerShell 7.4+ on x64 or ARM64 Windows and a local NTFS user
  profile. Use native PowerShell for native testing. Windows PowerShell 5.1
  is not sufficient.
- Default roots are `$HOME/.insouciance-forge` and
  `$HOME\.insouciance-forge` (Windows user profile). Use `--root` / `-Root`
  with an absolute path to an empty, dedicated user directory if needed;
  use the same root on subsequent invocations. Unix requires a private
  directory (0700) and trusted ancestry; Windows requires the root to be
  inside a standard user profile with trusted system-managed ancestors. Writes
  inside the profile must be limited to the user, SYSTEM and Administrators.
  Symlinks/junctions in the install location are refused.
  Use a local filesystem, not a shared or synced installation root.

## Install from a verified archive

Choose the exact `MAJOR.MINOR.PATCH` and native archive. Get the
archive SHA-256 from trusted release/build records independently of the
download; compare it to the candidate's sidecar. Do not use the digest of a
file you are attempting to authenticate as its expected digest. A sidecar
distributed alongside an archive does not by itself establish provenance.

Linux or macOS (set the path and pin from the trusted build records):

```sh
./installers/install.sh install --version 0.1.0 --archive "$archive" --sha256 "$digest"
"$HOME/.insouciance-forge/bin/insouciance-forge" --version
```

Windows:

```powershell
.\installers\install.ps1 install -Version 0.1.0 -Archive $archive -Sha256 $digest
& "$HOME\.insouciance-forge\bin\insouciance-forge.exe" --version
```

Omit the archive argument to download the exact asset from the project's
GitHub release at `vVERSION` over HTTPS. A trusted SHA-256 pin is still
required; there is no auto-update, latest-version discovery, or HTTP fallback.
Neither download mode nor local mode publishes anything.

## Update, roll back, reinstall, and uninstall

Use `update` with the new version and pin, plus the archive path when offline.
`install` and `update` have the same transaction semantics. The active command
is replaced only after verification; each verified version is retained under
the install root as an archive (including its license notices).

- `rollback --version 0.1.0` (Windows: `rollback -Version 0.1.0`) verifies and
  reactivates that retained version. It requires no download.
- `reinstall` with a version and no asset options verifies and reinstalls the
  retained archive. To repair a damaged cached archive, supply the original
  archive and pin, or just the original pin to download it again. A cached
  version cannot be replaced with a different digest.
- `uninstall` takes neither version nor asset options. It removes the managed
  command and retained archives, not other commands or profile settings.
  Empty management directories and the zero-length lock marker may remain.
  They can be removed manually after uninstall, when no installer is running,
  if they contain no user files.

If another installer holds the lock, wait for it to exit and retry. If a
process was killed during staging, the OS releases its lock and the next run
discards incomplete staging files. The prior command stays active until
atomic replacement. A verified archive may be retained even if activation
fails. On Windows, exit any running Forge processes and retry if file sharing
prevents activation or removal. This is process-interruption recovery, not a
filesystem backup or power-loss durability guarantee. Quarantined or blocked
executables may not run even when installation succeeds.

## Command naming and PATH

Archives contain `forge` (Windows: `forge.exe`). The only command installed
is `insouciance-forge` (`insouciance-forge.exe` on Windows), in Forge's private
`bin` directory. Foundry and other `forge` executables are left alone.
An unexpected occupant at the managed command path is refused, not replaced
or removed. Use the absolute path if another `insouciance-forge` already
resolves (including shell functions or aliases).

Adding the private directory to PATH is optional and manual. If you want
persistent resolution on Unix, append
`export PATH="${PATH:+$PATH:}$HOME/.insouciance-forge/bin"` to your own shell
startup file. On Windows, append the private `bin` directory to your **user**
Path in Environment Variables and open a fresh shell. Do not prepend it.
To undo this choice, remove only the entry you added. The installers never
modify the current or persistent PATH.

## What verification does and does not cover

The installer copies/downloads into private staging (64 MiB archive limit),
checks the pinned SHA-256 first, and validates the member set and the
package/version/target and executable digest in `BUILD-INFO.txt`. It rejects
links, duplicate names, case and file/directory collisions, path escapes and
device names. It streams only the fixed executable and build-info entries to
fixed staging paths; it never gives an archive path to an extractor. Each
archive is limited to 512 package members and 128 MiB of expanded data (Unix
also counts tar headers and padding; Windows bounds the ZIP32 central
directory separately). Retained archives are verified again before reuse.
If the root or live command was manually modified unexpectedly, the installer
fails closed. This protects against malformed input, other unprivileged
accounts and concurrent installer invocations; it does not protect against
a compromised account, administrator, script, interpreter or trust record.

The installer preserves local download markings and sets a download mark on
network-sourced executables. SHA-256 does not substitute for signing or
notarization. [macOS Gatekeeper](https://support.apple.com/en-us/102445)
may block an unnotarized candidate;
[PowerShell execution policy](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/about/about_execution_policies)
may block the installer itself, and Windows SmartScreen, application
control or enterprise policy may block unsigned executables. Use only
installer and binary files authorized by your organization. Do not strip
download markings, disable security controls, or change execution policy to
force installation or execution. If blocked, report the policy result and
use a signed/approved distribution when available.

## Maintainer verification

Run `python3 -B scripts/verify_installers.py` on Linux or Apple Silicon, or
`python -B scripts/verify_installers.py` on native Windows. Add
`--candidate /path/to/ARCHIVE` for an end-to-end test including CLI execution
from the private install directory with an empty PATH. The suites reuse a
verified native archive in existing Linux and Windows CI jobs; they require
no installer network access, artifact upload, or additional build.
Record actual host OS, architecture, source SHA and policy blocks. Release
publishing and Windows candidate uploads remain gated by the
[release runbook](release-candidates.md).
