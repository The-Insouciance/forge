"""Verify a trusted, already-built Forge archive on native Linux or Apple Silicon."""

import argparse
import hashlib
import os
from pathlib import Path
import platform
import re
import subprocess
import tarfile
import tempfile
import time

from package_release import PACKAGE, TARGETS, extract_file, sha256, verify_checksum
from smoke_release import smoke
from verify_runtime import linux_linkage, macos_linkage, output


LINUX_IMAGES = (
    "docker.io/library/ubuntu:24.04",
    "docker.io/library/debian:13-slim",
    "docker.io/library/fedora:44",
    "docker.io/library/alpine:3.24",
)
ARCH_IMAGE = "docker.io/library/archlinux:base"
LINUX_SMOKE = r'''
set -eu
test "$(uname -m)" = "$1"
. /etc/os-release
printf 'Container: %s; kernel: %s; machine: %s\n' "$PRETTY_NAME" "$(uname -r)" "$(uname -m)"
printf '%s  /candidate/forge\n' "$2" | sha256sum -c -
cd /candidate
version=$(PATH= ./forge --version)
test "$version" = "forge $3"
help=$(PATH= ./forge --help)
case "$help" in *inspect*requirements*doctor*) ;; *) exit 1 ;; esac
inspect=$(PATH= ./forge inspect)
test "$inspect" = 'Detected candidate ecosystems:
  Rust:
    - Cargo.toml
Project requirements have not been evaluated.'
requirements=$(PATH= ./forge requirements)
test "$requirements" = 'Declared requirements:
  Rust >= 1.85.0
    Source: Cargo.toml [package].rust-version

Local environment has not been evaluated.'
meets=$(PATH= ./forge doctor --rustc-version 1.85.0)
case "$meets" in *'meets the declared minimum.'*) ;; *) exit 1 ;; esac
status=0
below=$(PATH= ./forge doctor --rustc-version 1.84.0) || status=$?
test "$status" = 3
case "$below" in *'falls below the declared minimum.'*) ;; *) exit 1 ;; esac
'''


def verify_archive(archive: Path, source: str, target: str, binary: Path,
                   *, extract: bool) -> tuple[str, str, str]:
    if not re.fullmatch(r"[0-9a-f]{40}", source):
        raise ValueError("expected a full lowercase Git source SHA")
    checksum = archive.with_name(archive.name + ".sha256")
    verify_checksum(archive, checksum)
    with tarfile.open(archive, "r:gz") as package:
        members = package.getmembers()
        # Only read the recorded metadata and CLI. Never extract arbitrary paths.
        info = archive_member(members, "BUILD-INFO.txt")
        executable = archive_member(members, "forge")
        with package.extractfile(info) as stream:
            metadata = stream.read().decode("ascii")
        version, = re.findall(r"^Version: (\d+\.\d+\.\d+)$", metadata, re.MULTILINE)
        for field in (f"Package: {PACKAGE}", f"Source: {source}", f"Target: {target}"):
            if metadata.splitlines().count(field) != 1:
                raise ValueError(f"archive is missing the expected {field}")
        if archive.name != f"{PACKAGE}-{version}-{target}.tar.gz":
            raise ValueError(f"unexpected archive name: {archive.name}")
        fingerprint, = re.findall(r"^Executable SHA-256: ([0-9a-f]{64})$", metadata, re.MULTILINE)
        if extract:
            extract_file(package.extractfile(executable), binary)
            binary.chmod(executable.mode & 0o777)
        else:
            with package.extractfile(executable) as stream:
                if hashlib.file_digest(stream, "sha256").hexdigest() != fingerprint:
                    raise ValueError("archive member SHA-256 differs from BUILD-INFO.txt")
    if sha256(binary) != fingerprint or not os.access(binary, os.X_OK):
        raise ValueError("extracted executable SHA-256 or executable permissions do not match")
    print(f"Source: {source}\nTarget: {target}\nArchive SHA-256: {checksum.read_text().strip()}"
          f"\nExecutable SHA-256: {fingerprint}", flush=True)
    return version, fingerprint, metadata


def archive_member(members: list[tarfile.TarInfo], name: str) -> tarfile.TarInfo:
    matches = [item for item in members if item.name == name]
    if len(matches) != 1 or not matches[0].isfile():
        raise ValueError(f"expected exactly one regular archive member: {name}")
    return matches[0]


def linux(archive: Path, source: str, images: list[str]) -> None:
    arch = platform.machine()
    target = TARGETS["Linux"][arch]
    docker_arch = {"x86_64": "amd64", "aarch64": "arm64"}[arch]
    daemon = output("docker", "info", "--format", "{{.OSType}}/{{.Architecture}}", timeout=30)
    if daemon not in (f"linux/{arch}", f"linux/{docker_arch}"):
        raise RuntimeError(f"Docker server {daemon} does not match native Linux {arch}")
    print(f"Native host: Linux {arch} {platform.release()}; Docker server: {daemon}", flush=True)
    images = images or [*LINUX_IMAGES, *([ARCH_IMAGE] if arch == "x86_64" else [])]
    failures = []
    results = []
    with tempfile.TemporaryDirectory(prefix="forge-distribution-") as directory:
        bundle = Path(directory)
        bundle.chmod(0o755)
        version, fingerprint, metadata = verify_archive(archive, source, target, bundle / "forge",
                                                        extract=True)
        build_run = re.search(r"^GitHub Actions run: (\d+), attempt: (\d+)$", metadata,
                              re.MULTILINE)
        if os.environ.get("GITHUB_ACTIONS") == "true" and (
            build_run is None or build_run[1] != os.environ["GITHUB_RUN_ID"]
        ):
            raise ValueError("expected an archive from this workflow run")
        producer = build_run[0] if build_run else "Local build"
        print(producer, flush=True)
        linkage = linux_linkage(bundle / "forge", target)
        print(linkage, flush=True)
        (bundle / "forge").chmod(0o755)
        fixture = bundle / "Cargo.toml"
        fixture.write_text("[package]\nrust-version = '1.85'\n", encoding="ascii")
        fixture.chmod(0o644)
        for image in images:
            start = time.monotonic()
            identity = "-"
            print(f"\nTesting {image} natively on {arch}", flush=True)
            try:
                subprocess.run(["docker", "pull", "--platform", f"linux/{docker_arch}", image],
                               check=True, timeout=180)
                identity, image_os, image_arch, *digests = output(
                    "docker", "image", "inspect", "--format",
                    "{{.Id}} {{.Os}} {{.Architecture}} {{join .RepoDigests \" \"}}",
                    image, timeout=30,
                ).split()
                if (image_os, image_arch) != ("linux", docker_arch) or not digests:
                    raise RuntimeError(f"expected an identified native Linux/{docker_arch} image")
                print(f"Image ID: {identity}; repository digests: {', '.join(digests)}", flush=True)
                subprocess.run([
                    "docker", "run", "--rm", "--pull=never", "--network=none", "--read-only",
                    "--cap-drop=ALL", "--security-opt=no-new-privileges", "--user=65534:65534",
                    "--platform", f"linux/{docker_arch}",
                    "--mount", f"type=bind,src={bundle},dst=/candidate,readonly",
                    "--entrypoint=/bin/sh", identity, "-ec", LINUX_SMOKE,
                    "forge-distribution", arch, fingerprint, version,
                ], check=True, timeout=60)
                status = "passed"
            except (RuntimeError, subprocess.SubprocessError) as error:
                status = "failed"
                failures.append(image)
                print(f"{image}: {error}", flush=True)
            elapsed = time.monotonic() - start
            print(f"{image}: {status} ({elapsed:.1f}s)", flush=True)
            results.append(f"| {image} | {status} | {elapsed:.1f}s | {identity} |")
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with Path(summary).open("a", encoding="utf-8") as stream:
            stream.write(f"### Linux distribution compatibility: {target}\n\n"
                         f"{producer}\n\nSource: `{source}` · Archive: `{archive.name}` · "
                         f"Executable SHA-256: `{fingerprint}`\n\n{linkage}\n\n"
                         "| Image | Result | Time | Image ID |\n| --- | --- | --- | --- |\n"
                         + "\n".join(results) + "\n")
    if failures:
        raise RuntimeError("distribution checks failed: " + ", ".join(failures))


def macos(archive: Path, source: str, binary: Path) -> None:
    target = "aarch64-apple-darwin"
    if platform.machine() != "arm64" or output("sysctl", "-in", "sysctl.proc_translated") != "0":
        raise RuntimeError("macOS evidence requires native Apple Silicon, not Rosetta")
    version, _, metadata = verify_archive(archive, source, target, binary, extract=False)
    deployment, = re.findall(r"^Runtime: Mach-O arm64; compiler target ([\d.]+);", metadata,
                             re.MULTILINE)
    print(output("sw_vers"))
    print(macos_linkage(binary, target, deployment))
    archive_quarantine = "com.apple.quarantine" in output("xattr", str(archive)).splitlines()
    binary_quarantine = "com.apple.quarantine" in output("xattr", str(binary)).splitlines()
    print(f"Quarantine present: archive={archive_quarantine}, executable={binary_quarantine}")
    if archive_quarantine and not binary_quarantine:
        raise RuntimeError("quarantine was not propagated; re-extract with Archive Utility")
    if output("spctl", "--status", stderr=subprocess.STDOUT) != "assessments enabled":
        raise RuntimeError("Gatekeeper assessment is not enabled; no policy evidence")
    assessment = subprocess.run(
        ["spctl", "--assess", "--type", "execute", "--verbose=4", str(binary)],
        capture_output=True, text=True, timeout=30,
    )
    print(f"Gatekeeper assessment (exit {assessment.returncode}):\n"
          f"{assessment.stdout}{assessment.stderr}", flush=True)
    if assessment.returncode not in (0, 3) or (
        assessment.returncode == 3 and not assessment.stderr.startswith(f"{binary}: rejected")
    ):
        raise RuntimeError("Gatekeeper assessment did not produce an acceptance or rejection")
    if binary_quarantine and assessment.returncode != 0:
        print("Quarantined executable rejected by policy; no launch attempted.")
        return
    smoke(binary, version)
    print("Native extracted CLI smoke passed. Assessment is not notarization or first-launch evidence.")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--source", required=True, help="expected 40-digit source SHA from the build")
    parser.add_argument("--image", action="append", help="Linux image override (repeatable)")
    parser.add_argument("--binary", type=Path, help="macOS executable from an existing extraction")
    args = parser.parse_args()
    host = platform.system()
    if host == "Linux" and args.binary is None:
        linux(args.archive.resolve(), args.source, args.image)
    elif host == "Darwin" and args.binary is not None and args.image is None:
        macos(args.archive.resolve(), args.source, args.binary.resolve())
    else:
        parser.error("use --image only on native Linux or --binary on native Apple Silicon")


if __name__ == "__main__":
    main()
