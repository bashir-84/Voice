"""Fetch pinned build-time models; the application never runs this script."""
from pathlib import Path
import gzip
import hashlib
import json
import os
import sys
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "upstream-models.json"

def verify(file, entry):
    if file.stat().st_size != entry["size"]:
        raise ValueError(f"Incorrect size: {file.name}")
    digest = hashlib.sha1(f"blob {entry['size']}\\0".encode().replace(b"\\0", b"\x00"))
    with file.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            digest.update(chunk)
    if digest.hexdigest() != entry["sha"]:
        raise ValueError(f"Git blob hash mismatch: {file.name}")
    with gzip.open(file, "rb") as stream:
        while stream.read(1024 * 1024):
            pass

def main():
    manifest = json.loads(MANIFEST.read_text("utf-8"))
    dest = ROOT / "src-tauri" / "models"
    dest.mkdir(parents=True, exist_ok=True)
    for entry in manifest["models"]:
        file = dest / Path(entry["path"]).name
        if file.exists():
            verify(file, entry)
            print(f"Verified {file.name}")
            continue
        if "--check" in sys.argv:
            raise FileNotFoundError(f"Missing bundled model: {file.name}")
        url = f"https://raw.githubusercontent.com/{manifest['repository']}/{manifest['commit']}/{entry['path']}"
        partial = file.with_suffix(file.suffix + ".part")
        try:
            with urllib.request.urlopen(url, timeout=60) as response, partial.open("wb") as stream:
                while chunk := response.read(1024 * 1024):
                    stream.write(chunk)
            verify(partial, entry)
            os.replace(partial, file)
        finally:
            partial.unlink(missing_ok=True)
        print(f"Installed {file.name}")

if __name__ == "__main__":
    main()
