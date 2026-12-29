"""Build and verify an unpublished native release candidate from a clean checkout."""

import argparse
from collections import Counter
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import stat
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile

from release_version import release_version
from smoke_release import smoke
from verify_runtime import linux_linkage, macos_linkage, msvc_environment, windows_linkage


ROOT = Path(__file__).resolve().parents[1]
PACKAGE = "insouciance-forge"
TARGETS = {
    "Darwin": {"arm64": "aarch64-apple-darwin", "x86_64": "x86_64-apple-darwin"},
    "Linux": {"aarch64": "aarch64-unknown-linux-musl", "x86_64": "x86_64-unknown-linux-musl"},
    "Windows": {"arm64": "aarch64-pc-windows-msvc", "amd64": "x86_64-pc-windows-msvc"},
}

# Reviewed files in the exact registry packages used by the release build.
DUAL_LICENSE = ("LICENSE-APACHE", "LICENSE-MIT")
WINDOWS_LICENSE = ("license-apache-2.0", "license-mit")
RUSTIX_LICENSE = (*DUAL_LICENSE, "COPYRIGHT", "LICENSE-Apache-2.0_WITH_LLVM-exception")
CRATE_FILES = {
    "aligned@0.4.3": DUAL_LICENSE,
    "as-slice@0.2.1": DUAL_LICENSE,
    "bitflags@2.13.2": DUAL_LICENSE,
    "cfg-if@1.0.5": DUAL_LICENSE,
    "cvt@0.1.2": ("LICENSE",),
    "errno@0.3.15": DUAL_LICENSE,
    "fs_at@0.2.1": (),  # See FS_AT_NOTICE; missing in both crate and upstream.
    "libc@0.2.192": DUAL_LICENSE,
    "linux-raw-sys@0.12.1": RUSTIX_LICENSE,
    "rustix@1.1.7": RUSTIX_LICENSE,
    "semver@1.0.28": DUAL_LICENSE,
    "serde_spanned@1.1.3": DUAL_LICENSE,
    "stable_deref_trait@1.2.1": DUAL_LICENSE,
    "toml@1.2.3+spec-1.1.0": DUAL_LICENSE,
    "toml_datetime@1.1.3+spec-1.1.0": DUAL_LICENSE,
    "toml_parser@1.1.7+spec-1.1.0": DUAL_LICENSE,
    "winapi-util@0.1.11": ("COPYING", "LICENSE-MIT", "UNLICENSE"),
    "windows-link@0.2.1": WINDOWS_LICENSE,
    "windows-sys@0.52.0": WINDOWS_LICENSE,
    "windows-sys@0.61.2": WINDOWS_LICENSE,
    "windows-targets@0.52.6": WINDOWS_LICENSE,
    "windows_aarch64_msvc@0.52.6": WINDOWS_LICENSE,
    "windows_x86_64_msvc@0.52.6": WINDOWS_LICENSE,
    "winnow@1.0.5": ("LICENSE-MIT",),
}
FS_AT_NOTICE = """The locked fs_at 0.2.1 package names Robert Collins as author and
declares Apache-2.0. Neither the registry package nor the matching upstream
tree contains a standalone license or NOTICE file:
https://github.com/rbtcollins/fs_at/tree/e8b58a0682496a0c6ddc9eae80942a2f29a5a7e4
Apache-2.0.txt is the full standard license text from the pinned Rust toolchain,
not a file from fs_at. Confirm upstream attribution/notice completeness before
publishing a Windows release.
"""
RUST_LICENSES = (
    "Apache-2.0.txt", "BSD-2-Clause.txt", "CC-BY-SA-4.0.txt",
    "GCC-exception-3.1.txt", "GPL-2.0-only.txt", "GPL-3.0-or-later.txt",
    "ISC.txt", "LLVM-exception.txt", "MIT.txt", "NCSA.txt", "OFL-1.1.txt",
    "Unicode-3.0.txt",
)


def output(*command: str) -> str:
    return subprocess.check_output(command, cwd=ROOT, encoding="utf-8").strip()


def source_sha() -> str:
    if output("git", "status", "--porcelain"):
        raise RuntimeError("release rehearsal requires a clean checkout")
    source = output("git", "rev-parse", "HEAD")
    if os.environ.get("GITHUB_ACTIONS") == "true":
        if source != os.environ["GITHUB_SHA"]:
            raise RuntimeError("expected the workflow's exact commit")
        if (os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch"
                and os.environ["GITHUB_REF"] != "refs/heads/main"):
            raise RuntimeError("artifact rehearsal must run from main")
    return source


def build(target: str, env: dict[str, str] | None, link_map: Path) -> tuple[dict, Path, list[dict]]:
    # Build output identifies the exact package IDs compiled, including build units.
    command = ["cargo", "build" if env is None else "rustc", "--locked", "--release",
               "--target", target, "--bin", "forge", "--message-format=json-render-diagnostics"]
    if env is not None:
        command += ["--", "-C", f"link-arg=/MAP:{link_map}"]
    messages = subprocess.check_output(command, cwd=ROOT, env=env, encoding="utf-8")
    artifacts = [
        item for line in messages.splitlines()
        if (item := json.loads(line))["reason"] == "compiler-artifact"
    ]
    metadata = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1",
                                 "--filter-platform", target))
    packages = {package["id"]: package for package in metadata["packages"]}
    forge = packages[metadata["resolve"]["root"]]
    if forge["name"] != PACKAGE:
        raise RuntimeError("expected the Forge package")
    release_version(forge["version"])
    executable, = (
        Path(item["executable"]) for item in artifacts
        if item["package_id"] == forge["id"] and item["target"]["name"] == "forge"
        and item["target"]["kind"] == ["bin"] and item["executable"]
    )
    dependencies = sorted({item["package_id"] for item in artifacts} - {forge["id"]})
    return forge, executable, [packages[identity] for identity in dependencies]


def copy_material(source: Path, destination: Path) -> None:
    if not source.is_file() or not source.stat().st_size:
        raise RuntimeError(f"missing license material: {source}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)


def collect_materials(stage: Path, target: str, dependencies: list[dict]) -> list[str]:
    copy_material(ROOT / "LICENSE", stage / "LICENSE")
    rust_docs = Path(output("rustc", "--print", "sysroot")) / "share" / "doc" / "rust"
    rust = stage / "licenses" / "rust"
    copy_material(rust_docs / "COPYRIGHT-library.html", rust / "COPYRIGHT-library.html")
    for name in RUST_LICENSES:
        copy_material(rust_docs / "licenses" / name, rust / "licenses" / name)
    runtime_notices = ["licenses/compiler-builtins/LICENSE.txt"]
    if target.endswith("-linux-musl"):
        runtime_notices += ["licenses/musl-1.2.5/COPYRIGHT", "licenses/gcc-crt/NOTICE.txt",
                            "licenses/llvm-libunwind/LICENSE.TXT"]
    for name in runtime_notices:
        path = Path(name)
        copy_material(ROOT / path, stage / path)

    identities = []
    for package in dependencies:
        identity = f'{package["name"]}@{package["version"]}'
        if package["source"] != "registry+https://github.com/rust-lang/crates.io-index":
            raise RuntimeError(f"unreviewed dependency source: {identity}")
        if identity not in CRATE_FILES:
            raise RuntimeError(f"license inventory needs review for {identity}")
        identities.append(identity)
        destination = stage / "licenses" / identity.replace("@", "-")
        if identity == "fs_at@0.2.1":
            print("License review gap: fs_at@0.2.1 (see licenses/fs_at-0.2.1/REVIEW-NOTE.txt)")
            copy_material(rust_docs / "licenses" / "Apache-2.0.txt",
                          destination / "Apache-2.0.txt")
            (destination / "REVIEW-NOTE.txt").write_text(FS_AT_NOTICE, encoding="utf-8", newline="\n")
            continue
        root = Path(package["manifest_path"]).parent
        for name in CRATE_FILES[identity]:
            copy_material(root / name, destination / name)
    return sorted(identities)


def create_archive(archive: Path, stage: Path, names: list[str], windows: bool) -> None:
    if windows:
        with zipfile.ZipFile(archive, "x") as package:
            for name in sorted(names):
                member = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                member.create_system = 3
                mode = 0o755 if name == "forge.exe" else 0o644
                member.external_attr = (stat.S_IFREG | mode) << 16
                package.writestr(member, (stage / name).read_bytes(), zipfile.ZIP_DEFLATED, 9)
    else:
        with (archive.open("xb") as output,
              gzip.GzipFile(filename="", fileobj=output, mode="wb", mtime=0) as compressed,
              tarfile.open(fileobj=compressed, mode="w|", format=tarfile.USTAR_FORMAT) as package):
            for name in sorted(names):
                member = tarfile.TarInfo(name)
                member.mode = 0o755 if name == "forge" else 0o644
                with (stage / name).open("rb") as stream:
                    member.size = os.fstat(stream.fileno()).st_size
                    package.addfile(member, stream)


def extract_archive(archive: Path, destination: Path, names: list[str], windows: bool) -> None:
    # Compare exact member names (including duplicate detection) before any writes.
    # Copy file streams rather than delegating path handling to an archive extractor.
    if windows:
        with zipfile.ZipFile(archive) as package:
            members = package.infolist()
            if Counter(item.filename for item in members) != Counter(names):
                raise RuntimeError("unexpected ZIP archive contents")
            for member in members:
                mode = member.external_attr >> 16
                if member.is_dir() or stat.S_IFMT(mode) not in (0, stat.S_IFREG):
                    raise RuntimeError(f"not a regular ZIP member: {member.filename}")
                extract_file(package.open(member), destination / member.filename)
    else:
        with tarfile.open(archive, "r:gz") as package:
            members = package.getmembers()
            if Counter(item.name for item in members) != Counter(names):
                raise RuntimeError("unexpected tar archive contents")
            for member in members:
                if not member.isfile():
                    raise RuntimeError(f"not a regular tar member: {member.name}")
                path = destination / member.name
                extract_file(package.extractfile(member), path)
                path.chmod(member.mode & 0o777)


def extract_file(stream, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with stream, path.open("xb") as destination:
        shutil.copyfileobj(stream, destination)


def checksum_line(archive: Path) -> str:
    return f"{sha256(archive)}  {archive.name}\n"


def archive_name(version: str, target: str) -> str:
    extension = "zip" if target.endswith("-windows-msvc") else "tar.gz"
    return f"{PACKAGE}-{version}-{target}.{extension}"


def sha256(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_checksum(archive: Path, checksum: Path) -> None:
    if checksum.read_text(encoding="ascii") != checksum_line(archive):
        raise ValueError("archive SHA-256 checksum mismatch")


def loaderless_smoke(binary: Path, version: str, scratch: Path) -> None:
    # No shell, /lib, /usr, or loader exists inside this root. Drop privileges
    # before executing even though creating the chroot requires sudo on CI.
    root = scratch / "no-loader"
    root.mkdir()
    shutil.copy2(binary, root / "forge")
    (root / "Cargo.toml").write_text("[package]\nrust-version = '1.85'\n", encoding="utf-8")
    command = ["sudo", "-n", "chroot", "--userspec=65534:65534", "--groups=65534",
               str(root), "/forge"]
    for args, expected in ((["--version"], f"forge {version}\n"),
                           (["requirements"], "Declared requirements:\n  Rust >= 1.85.0\n"
                            "    Source: Cargo.toml [package].rust-version\n\n"
                            "Local environment has not been evaluated.\n")):
        result = subprocess.run(command + args, capture_output=True, check=True,
                                encoding="utf-8", timeout=30)
        if result.stdout != expected or result.stderr:
            raise RuntimeError(f"unexpected output in loaderless root: {result}")
    print(f"Native execution passed ({platform.release()}) in a loaderless root as UID 65534.")


def verify(archive: Path, checksum: Path, stage: Path, names: list[str],
           binary_name: str, version: str, scratch: Path, windows: bool, loaderless: bool) -> None:
    verify_checksum(archive, checksum)
    corrupt_dir = scratch / "corrupt"
    corrupt_dir.mkdir()
    corrupt = corrupt_dir / archive.name
    shutil.copyfile(archive, corrupt)
    with corrupt.open("ab") as stream:
        stream.write(b"corruption")
    try:
        verify_checksum(corrupt, checksum)
    except ValueError:
        print("Corruption test: modified archive rejected by SHA-256 check")
    else:
        raise RuntimeError("corruption test did not reject the modified archive")

    extracted = scratch / "extracted"
    extracted.mkdir()
    extract_archive(archive, extracted, names, windows)
    for name in names:
        if (extracted / name).read_bytes() != (stage / name).read_bytes():
            raise RuntimeError(f"extracted file does not match staged file: {name}")
    binary = extracted / binary_name
    if not windows and not binary.stat().st_mode & stat.S_IXUSR:
        raise RuntimeError("archive did not preserve the executable bit")
    smoke(binary, version)
    print("Extracted executable smoke test passed.")
    if loaderless:
        loaderless_smoke(binary, version, scratch)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test", action="store_true", help="run the native release test suite first")
    parser.add_argument("--loaderless", action="store_true", help="test Linux using sudo chroot")
    args = parser.parse_args()
    source = source_sha()
    system = platform.system()
    target = TARGETS[system][platform.machine().lower()]
    if args.loaderless and system != "Linux":
        parser.error("--loaderless is only valid on Linux")
    if os.environ.get("GITHUB_ACTIONS") == "true" and target != os.environ["RUST_TARGET"]:
        raise RuntimeError(f"runner platform {target} does not match the matrix target")
    toolchain = tomllib.loads((ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))
    rust = dict(line.split(": ", 1) for line in output("rustc", "-vV").splitlines()[1:])
    host = target.replace("-linux-musl", "-linux-gnu")
    if rust["release"] != toolchain["toolchain"]["channel"] or rust["host"] != host:
        raise RuntimeError(f"expected pinned Rust on {host}, got {rust['release']} on {rust['host']}")
    print(f"Source: {source}\nNative target: {target}\nRust: {rust['release']}", flush=True)
    if args.test:
        subprocess.run(["cargo", "test", "--locked", "--release", "--all-features",
                        "--target", target], cwd=ROOT, check=True)
    windows = system == "Windows"
    binary_name = "forge.exe" if windows else "forge"

    temp_base = os.environ.get("RUNNER_TEMP")
    with tempfile.TemporaryDirectory(prefix="forge-candidate-", dir=temp_base) as temporary:
        scratch = Path(temporary).resolve()
        link_map = scratch / "forge.map"
        env, dumpbin, toolset = msvc_environment(target) if windows else (None, None, "")
        forge, built_binary, dependencies = build(target, env, link_map)
        version = forge["version"]
        name = archive_name(version, target)
        archive = scratch / name
        checksum = scratch / f"{name}.sha256"
        stage = scratch / "stage"
        stage.mkdir()
        binary = stage / binary_name
        shutil.copy2(built_binary, binary)
        if windows:
            linkage = f"{toolset}\n{windows_linkage(binary, target, dumpbin, link_map)}"
        elif system == "Darwin":
            deployment = output("rustc", "--print=deployment-target", "--target", target)
            linkage = macos_linkage(binary, target, deployment.split("=")[1])
        else:
            linkage = linux_linkage(binary, target)
        fingerprint = sha256(binary)
        print(f"Executable SHA-256: {fingerprint}\nNative linkage: {linkage}")
        workflow = ""
        if os.environ.get("GITHUB_ACTIONS") == "true":
            run = os.environ["GITHUB_RUN_ID"]
            attempt = os.environ["GITHUB_RUN_ATTEMPT"]
            workflow = f"GitHub Actions run: {run}, attempt: {attempt}\n"
            print(workflow, end="")
        (stage / "BUILD-INFO.txt").write_text(
            f"Package: {PACKAGE}\nVersion: {version}\nSource: {source}\n"
            f"Target: {target}\nRust: {rust['release']} ({rust['commit-hash']})\n"
            f"Executable SHA-256: {fingerprint}\n{workflow}"
            f"Runtime: {linkage}\n",
            encoding="ascii",
            newline="\n",
        )
        identities = collect_materials(stage, target, dependencies)
        print("Locked build packages: " + ", ".join(identities))
        names = sorted(path.relative_to(stage).as_posix() for path in stage.rglob("*")
                       if path.is_file())
        create_archive(archive, stage, names, windows)
        checksum.write_text(checksum_line(archive), encoding="ascii", newline="\n")
        verify(archive, checksum, stage, names, binary_name, version, scratch, windows, args.loaderless)
        if source_sha() != source:
            raise RuntimeError("source changed during rehearsal")
        verified = Path(tempfile.mkdtemp(prefix="forge-verified-", dir=temp_base)).resolve()
        archive = Path(shutil.move(archive, verified))
        checksum = Path(shutil.move(checksum, verified))

    print(f"Verified: {archive}\n{checksum.read_text(encoding='ascii').strip()}")
    if os.environ.get("GITHUB_ACTIONS") == "true":
        with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as outputs:
            outputs.write(f"archive={archive.as_posix()}\nchecksum={checksum.as_posix()}\n")


if __name__ == "__main__":
    main()
