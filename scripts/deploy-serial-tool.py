"""Remote transaction run by deploy-vps.ps1 over SSH on Linux."""
import base64
import ctypes
import fcntl
import hashlib
import json
import os
from pathlib import Path
import tempfile

DEST = Path("/srv/app-releases/serial-tool")
NAME = "SerialTool.exe"
MANIFEST = "manifest.json"


def validate_tree(root):
    latest = root / "latest"
    for directory, expected in (
        (root, {MANIFEST, "latest"}),
        (latest, {NAME, NAME + ".sha256"}),
    ):
        if not directory.is_dir() or directory.is_symlink():
            raise RuntimeError(f"Unexpected mirror path {directory}")
        items = list(directory.iterdir())
        if {item.name for item in items} != expected or any(item.is_symlink() for item in items):
            raise RuntimeError(f"Unexpected mirror contents in {directory}")
    for path in (root / MANIFEST, latest / NAME, latest / (NAME + ".sha256")):
        if not path.is_file():
            raise RuntimeError(f"Unexpected file type at {path}")


def verify(root, version, digest):
    validate_tree(root)
    exe = root / "latest" / NAME
    package = json.loads((root / MANIFEST).read_text(encoding="utf-8"))
    if (package["version"] != version or package["packages"][0]["sha256"] != digest
            or exe.stat().st_size != package["packages"][0]["sizeBytes"]
            or hashlib.sha256(exe.read_bytes()).hexdigest() != digest
            or (exe.parent / (NAME + ".sha256")).read_text().strip() != f"{digest}  {NAME}"):
        raise RuntimeError("Mirror integrity check failed")


def exchange(stage):
    # RENAME_EXCHANGE keeps the executable, checksum and manifest in one generation.
    rename = ctypes.CDLL(None, use_errno=True).renameat2
    if rename(-100, os.fsencode(stage), -100, os.fsencode(DEST), 2):
        raise OSError(ctypes.get_errno(), "Atomic directory exchange failed")


def deploy(manifest, binary):
    validate_tree(DEST)
    version = manifest["version"]
    digest = manifest["packages"][0]["sha256"]
    if not binary:
        verify(DEST, version, digest)
        return
    old = json.loads((DEST / MANIFEST).read_text(encoding="utf-8"))
    if tuple(map(int, version.split("."))) < tuple(map(int, old["version"].split("."))):
        raise RuntimeError("Refusing to downgrade a newer mirror")
    if old["version"] == version:
        verify(DEST, version, digest)
        return
    with tempfile.TemporaryDirectory(dir=DEST.parent, prefix=".serial-tool-") as tmp:
        stage = Path(tmp)
        latest = stage / "latest"
        latest.mkdir()
        (latest / NAME).write_bytes(binary)
        (latest / (NAME + ".sha256")).write_text(f"{digest}  {NAME}\n", encoding="ascii")
        text = json.dumps(manifest, ensure_ascii=False, indent=4) + "\n"
        (stage / MANIFEST).write_text(text, encoding="utf-8")
        for path in [stage, latest, stage / MANIFEST, latest / NAME, latest / (NAME + ".sha256")]:
            path.chmod(0o755 if path.is_dir() else 0o644)
        verify(stage, version, digest)
        exchange(stage)
        try:
            verify(DEST, version, digest)
        except Exception:
            exchange(stage)
            raise


if __name__ == "__main__":
    metadata = json.loads(base64.b64decode("__MANIFEST__", validate=True))
    payload = base64.b64decode("__EXECUTABLE__", validate=True)
    lock = os.open(DEST.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX)
        deploy(metadata, payload)
        print("Verified server files for", metadata["tagName"])
    finally:
        os.close(lock)
