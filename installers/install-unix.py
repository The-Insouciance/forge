"""Transaction and tar verifier for the POSIX installer (standard library only)."""

import argparse
import contextlib
import fcntl
import gzip
import hashlib
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import time
import urllib.request


PACKAGE = "insouciance-forge"
VERSION = r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}"
DIGEST = r"[a-f0-9]{64}"
ASSET_LIMIT = 64 * 1024 * 1024
CONTENT_LIMIT = 128 * 1024 * 1024
DOWNLOADS = "https://github.com/The-Insouciance/forge/releases/download"
QUARANTINE = "com.apple.quarantine"
CHUNK = 64 * 1024


def require(condition, message):
    if not condition:
        raise ValueError(message)


def target():
    system = os.uname().sysname
    machine = os.uname().machine
    if system == "Darwin":
        # uname reports x86_64 in Rosetta. Prefer the native executable.
        arm = subprocess.run(
            ["/usr/sbin/sysctl", "-n", "hw.optional.arm64"],
            capture_output=True, check=False,
        )
        if arm.stdout.strip() == b"1":
            machine = "arm64"
    arch = {"x86_64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(machine)
    suffix = {"Darwin": "apple-darwin", "Linux": "unknown-linux-musl"}.get(system)
    require(arch and suffix, f"unsupported OS or architecture: {system} {machine}")
    return f"{arch}-{suffix}"


def entry(path):
    try:
        return path.lstat()
    except FileNotFoundError:
        return None


def directory(path, *, private=True, create=True):
    if create:
        try:
            path.mkdir(mode=0o700)
        except FileExistsError:
            pass
    info = path.lstat()
    allowed = (os.getuid(),) if private else (0, os.getuid())
    # Sticky system temp directories are safe ancestors of a private root.
    writable = info.st_mode & 0o022
    sticky = not private and info.st_uid == 0 and info.st_mode & stat.S_ISVTX
    require(stat.S_ISDIR(info.st_mode) and info.st_uid in allowed and (not writable or sticky),
            f"unsafe installation directory: {path}")
    if sys.platform == "darwin":
        listing = subprocess.check_output(["/bin/ls", "-blde", str(path)])
        require(not any(re.match(rb"^\s+[0-9]+:.*\ballow\b", line)
                        for line in listing.splitlines()[1:]), f"unsafe directory ACL: {path}")
    if private:
        require(not info.st_mode & 0o077, f"installation directory must be private (0700): {path}")


def regular(path):
    info = entry(path)
    if info is None:
        return False
    require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
            and info.st_nlink == 1 and not info.st_mode & 0o022,
            f"unsafe managed file: {path}")
    return True


@contextlib.contextmanager
def locked(root):
    for parent in reversed(root.parents):
        directory(parent, private=False)
    directory(root)
    lock = root / ".insouciance-forge-install-v1.lock"
    if not regular(lock):
        # Ignore the lock so simultaneous initializers can race to acquire it.
        require(all(item == lock for item in root.iterdir()), "installation root is not empty")
    descriptor = os.open(lock, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    with os.fdopen(descriptor, "rb") as handle:
        regular(lock)
        require(os.fstat(handle.fileno()).st_size == 0, "invalid installer lock")
        try:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise ValueError("another Forge installer is running") from None
        yield


def copy_bounded(source, dest, limit, deadline=None):
    size = 0
    read = getattr(source, "read1", source.read)
    while block := read(CHUNK):
        size += len(block)
        require(size <= limit, "archive exceeds size limit")
        require(deadline is None or time.monotonic() < deadline, "download timed out")
        dest.write(block)
    return size


def digest(path):
    with path.open("rb") as stream:
        require(os.fstat(stream.fileno()).st_size <= ASSET_LIMIT, "file exceeds size limit")
        return hashlib.file_digest(stream, "sha256").hexdigest()


class HTTPSOnly(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        require(newurl.startswith("https://"), "refusing non-HTTPS redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def quarantine(path):
    if sys.platform != "darwin":
        return None
    xattr = "/usr/bin/xattr"
    names = subprocess.check_output([xattr, str(path)]).splitlines()
    if QUARANTINE.encode() in names:
        result = subprocess.check_output([xattr, "-px", QUARANTINE, str(path)])
        require(len(result) <= 8192, "invalid quarantine attribute")
        return bytes.fromhex(result.decode()).hex()
    return None


def mark(path, value):
    if value:
        subprocess.run(["/usr/bin/xattr", "-wx", QUARANTINE, value, str(path)], check=True)


def acquire(args, name, archive, cached):
    if args.archive is not None or cached is not None:
        local = cached or Path(args.archive).absolute()
        # Avoid blocking on a FIFO/device, and never follow a final symlink.
        fd = os.open(local, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        with os.fdopen(fd, "rb") as source, archive.open("xb") as dest:
            require(stat.S_ISREG(os.fstat(source.fileno()).st_mode), "archive must be a regular file")
            zone = quarantine(local)
            copy_bounded(source, dest, ASSET_LIMIT)
    else:
        url = f"{DOWNLOADS}/v{args.version}/{name}"
        opener = urllib.request.build_opener(HTTPSOnly())
        with opener.open(url, timeout=20) as source, archive.open("xb") as dest:
            copy_bounded(source, dest, ASSET_LIMIT, time.monotonic() + 180)
        zone = (f"0081;{int(time.time()):x};Forge Installer;".encode().hex()
                if sys.platform == "darwin" else None)
    return zone


def member_path(name, paths):
    parts = name.split("/")
    require(len(name) <= 240 and len(parts) <= 8 and all(
        re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.+-]*", part)
        and not part.endswith(".")
        and not re.fullmatch(r"(?i:CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])", part.split(".")[0])
        for part in parts
    ), "unsafe archive member path")
    require(name in {"forge", "BUILD-INFO.txt", "LICENSE"}
            or (parts[0] == "licenses" and len(parts) > 1), "unexpected archive member")
    for index in range(1, len(parts) + 1):
        path = "/".join(parts[:index])
        key = path.lower()
        leaf = index == len(parts)
        old = paths.get(key)
        require(old is None or (not leaf and old == (path, False)),
                "duplicate member, case collision, or file/directory conflict")
        paths[key] = (path, leaf)


def extract(archive, stage, version, triple):
    # Bound the *entire* decompressed stream, including extension headers and padding.
    raw = stage / "payload.tar"
    with gzip.open(archive, "rb") as source, raw.open("xb") as dest:
        copy_bounded(source, dest, CONTENT_LIMIT)
    binary = stage / "command"
    metadata = stage / "build-info"
    paths = {}
    count = 0
    with tarfile.open(raw, mode="r|", bufsize=CHUNK) as package:
        for member in package:
            count += 1
            require(count <= 512, "archive member count exceeds limit")
            require(member.type in (tarfile.REGTYPE, tarfile.AREGTYPE)
                    and member.sparse is None and 0 <= member.size <= CONTENT_LIMIT,
                    "invalid archive member type, size or count")
            member_path(member.name, paths)
            if member.name == "forge":
                with package.extractfile(member) as source, binary.open("xb") as dest:
                    require(copy_bounded(source, dest, ASSET_LIMIT) > 0, "empty executable")
            elif member.name == "BUILD-INFO.txt":
                require(member.size <= 65536, "oversized build metadata")
                with package.extractfile(member) as source, metadata.open("xb") as dest:
                    copy_bounded(source, dest, 65536)
        end = package.offset
    with raw.open("rb") as stream:
        stream.seek(end)
        require(stream.read(1024) == bytes(1024), "missing tar end marker")
        while padding := stream.read(CHUNK):
            require(not any(padding), "unexpected data after tar end marker")
    require({"forge", "build-info.txt", "license"} <= paths.keys(), "missing package members")
    lines = metadata.read_text(encoding="ascii").splitlines()
    fingerprint = digest(binary)
    for label, expected in (("Package", PACKAGE), ("Version", version), ("Target", triple),
                            ("Executable SHA-256", fingerprint)):
        prefix = label + ": "
        require([line for line in lines if line.startswith(prefix)] == [prefix + expected],
                f"build metadata does not match {label}")
    return binary, fingerprint


def clear_stage(stage):
    if entry(stage) is not None:
        directory(stage, create=False)
        # This directory only ever contains these installer-generated files.
        for path in stage.iterdir():
            require(path.name in {"asset", "command", "payload.tar", "build-info"} and regular(path),
                    "unexpected installer staging content")
            path.unlink()
        stage.rmdir()


def install(args, root, triple):
    with locked(root):
        stage = root / ".insouciance-forge-stage"
        clear_stage(stage)
        bins, versions, claims = (root / name for name in ("bin", "versions", "claims"))
        for path in (bins, versions, claims):
            directory(path)
        active = bins / PACKAGE
        has_active = regular(active)
        if has_active:
            require(regular(claims / digest(active)), "refusing to replace or remove an unrelated command")
        archives = {}
        for archive in versions.iterdir():
            match = re.fullmatch(f"({VERSION})-({DIGEST})\\.tar\\.gz", archive.name)
            require(match and regular(archive) and match[1] not in archives,
                    "unexpected entry in Forge version cache")
            archives[match[1]] = (archive, match[2])
        if args.action == "uninstall":
            if has_active:
                active.unlink()
            for archive, _ in archives.values():
                archive.unlink()
            for claim in claims.iterdir():
                require(re.fullmatch(DIGEST, claim.name) and regular(claim), "invalid ownership record")
                claim.unlink()
            print("Forge uninstalled.")
            return

        old = archives.get(args.version)
        cached = args.action == "rollback" or (args.action == "reinstall" and not args.archive and not args.sha256)
        if cached:
            require(old is not None, "requested version is not retained")
        expected = old[1] if cached else args.sha256.lower()
        if old:
            require(expected == old[1], "retained version is pinned to a different archive digest")
        name = f"{PACKAGE}-{args.version}-{triple}.tar.gz"
        if args.archive:
            require(Path(args.archive).name == name, f"expected archive named {name}")
        directory(stage)
        try:
            archive = stage / "asset"
            zone = acquire(args, name, archive, old[0] if cached else None)
            require(digest(archive) == expected, "archive SHA-256 mismatch")
            binary, fingerprint = extract(archive, stage, args.version, triple)
            binary.chmod(0o700)
            if old and regular(old[0]):
                zone = quarantine(old[0]) or zone
            mark(binary, zone)
            if not cached:
                mark(archive, zone)
                os.replace(archive, versions / f"{args.version}-{expected}.tar.gz")
            claim = claims / fingerprint
            if not regular(claim):
                with claim.open("xb"):
                    pass
            # One same-filesystem rename is the activation commit point.
            os.replace(binary, active)
        finally:
            clear_stage(stage)
        print(f"Forge {args.version}: {active}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("install", "update", "rollback", "reinstall", "uninstall"))
    parser.add_argument("--version")
    parser.add_argument("--root", type=Path, default=Path.home() / ".insouciance-forge")
    parser.add_argument("--archive")
    parser.add_argument("--sha256")
    args = parser.parse_args()
    if args.action == "uninstall":
        if args.version is not None or args.archive is not None or args.sha256 is not None:
            parser.error("uninstall does not accept a version or asset")
    elif not re.fullmatch(VERSION, args.version or ""):
        parser.error("provide --version MAJOR.MINOR.PATCH")
    if args.action == "rollback" and (args.archive is not None or args.sha256 is not None):
        parser.error("rollback uses only a retained archive")
    if ((args.action in {"install", "update"} or args.archive is not None or args.sha256 is not None)
            and not re.fullmatch(DIGEST, (args.sha256 or "").lower())):
        parser.error("provide a trusted 64-digit --sha256 pin")
    root = args.root
    if not root.is_absolute() or ".." in root.parts or root == Path(root.anchor):
        parser.error("--root must be an absolute dedicated directory without '..'")
    if any(ord(char) < 32 or ord(char) == 127 for char in str(root)):
        parser.error("--root cannot contain control characters")
    os.umask(0o077)
    try:
        require(sys.version_info >= (3, 11), "Python 3.11 or newer is required")
        if args.action == "uninstall" and entry(root) is None:
            print("Forge is not installed.")
            return
        install(args, root, None if args.action == "uninstall" else target())
    except (OSError, ValueError, tarfile.TarError, EOFError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Forge installer: {error}\n")


if __name__ == "__main__":
    main()
