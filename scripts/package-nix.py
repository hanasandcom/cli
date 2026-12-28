"""Package the public Nix flake using the just-built Linux release hashes."""
import io
import json
import sys
import tarfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent
out = Path(sys.argv[1])
release = json.loads((out / "cli-releases/latest.json").read_text())
assets = {name: release["assets"][name] for name in ("hanasand-linux-arm64", "hanasand-linux-amd64")}
pin = {"version": release["version"], "assets": assets}
files = {name: (root / name).read_bytes() for name in ("flake.nix", "flake.lock")}
files["nix-assets.json"] = (json.dumps(pin, indent=2) + "\n").encode()
archive = out / "hanasand-cli.tar.gz"
temporary = archive.with_suffix(".tmp")
with tarfile.open(temporary, "w:gz") as tar:
    for name, data in files.items():
        item = tarfile.TarInfo(f"hanasand-cli/{name}")
        item.size = len(data)
        tar.addfile(item, io.BytesIO(data))
temporary.replace(archive)
