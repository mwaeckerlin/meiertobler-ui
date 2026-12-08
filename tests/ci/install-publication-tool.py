"""Install the Distribution server for the loopback test from a verified archive."""

import argparse
import hashlib
import io
import os
from pathlib import Path
import platform
import tarfile
import tempfile
import urllib.request


def install(destination):
    arch = {"x86_64": "amd64", "aarch64": "arm64"}.get(platform.machine())
    if platform.system() != "Linux" or not arch:
        raise SystemExit("The registry test requires Linux on amd64 or arm64.")
    asset = f"registry_3.1.3_linux_{arch}.tar.gz"
    url = f"https://github.com/distribution/distribution/releases/download/v3.1.3/{asset}"
    digest = {
        "amd64": "f5aab6783c3cadcb8b9631a21455d7fd5c51cc19beccdac810231c39cc6c12be",
        "arm64": "4dedb612b0efc4f73aad69fe767fd9c912a91e7f40c0dd92e71ecc2c11963f32",
    }[arch]

    cache = Path(__file__).resolve().parents[2] / "build" / "publication-tools"
    cache.mkdir(parents=True, exist_ok=True)
    source = cache / f"{digest}-{asset}"
    if source.exists():
        data = source.read_bytes()
    else:
        with urllib.request.urlopen(url, timeout=90) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != digest:
        raise SystemExit(f"Checksum mismatch for {asset}")
    if not source.exists():
        with tempfile.NamedTemporaryFile(dir=cache, delete=False) as download:
            download.write(data)
        os.replace(download.name, source)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        data = archive.extractfile("registry").read()
    destination.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=destination, delete=False) as binary:
        binary.write(data)
    os.chmod(binary.name, 0o755)
    os.replace(binary.name, destination / "registry")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    install(args.destination)
