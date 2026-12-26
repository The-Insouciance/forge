# Release-candidate rehearsal

On GitHub, a maintainer can run **Actions → Release candidate → Run workflow**
on `main`, or run `gh workflow run release-candidate.yml --ref main`. The
workflow must already be on `main` to dispatch it. Ordinary PR CI does not run
packaging. This workflow creates no release, tag, or registry package.

Open the workflow run to see each job's source SHA, native target, verification,
and upload result. Download a successful target's artifact from the run's
**Artifacts** section, or run `gh run download RUN_ID --name ARTIFACT_NAME`.
Names include the target, source SHA, and run attempt. A successful job uploads
its files without waiting for the others. Count each of the six targets at the
same source SHA; queued, skipped, canceled, or failed jobs do not count.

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
The archive's `BUILD-INFO.txt` records its source commit and target.

## Rehearse locally

From a clean, trusted checkout, use the pinned Rust toolchain, Python 3.11
or newer, and the native linker tools already installed for the target. Run
`python3 -B scripts/package_release.py` (Windows: `python -B scripts/package_release.py`).
The script uses the native Rust host, builds with the lockfile, and prints the
source commit, package and loader inventory, and verified output paths. It
checks the exact archive entries and checksum, rejects a deliberately corrupted
copy, and exercises the extracted binary in a temporary directory with an empty
PATH. The verified archive and checksum are left in a fresh temporary output
directory.

## Materials and release limits

The release build's Cargo JSON lists the actual compiled package IDs, including
build units; locked, target-filtered Cargo metadata locates their source
directories. The packager requires the reviewed license/notice files from
those exact crate versions, not text inferred from SPDX identifiers or a sweep
of the whole lockfile. It also includes Forge's LICENSE and the pinned Rust
toolchain's standard-library copyright report and shipped license texts. Review
the file inventory when the lockfile or toolchain changes.

The Windows-only `fs_at` 0.2.1 registry package and matching upstream source
tree have no standalone license or NOTICE file. Its manifest declares
Apache-2.0. The candidate includes the full standard Apache-2.0 text plus a note
identifying the source and gap; confirm upstream attribution and notice
completeness before publishing Windows binaries.

The native loader inventory (`otool`, `readelf`, or `dumpbin`) goes into the job
log; system libraries are not bundled. Check runtime requirements on clean
systems, especially the Windows CRT, and confirm redistribution terms for any
non-system runtime material before publication. These are unsigned candidates,
tested only on the hosts that completed the rehearsal. No older OS baseline,
universal Linux support, installer, or update/removal behavior is verified.
