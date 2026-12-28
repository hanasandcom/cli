"""Verify the staged bytes and execute each native binary."""
import hashlib
import json
import platform
import subprocess
import sys
from pathlib import Path

os_name = {"win32": "windows", "darwin": "darwin", "linux": "linux"}[sys.platform]
cpu = {"x86_64": "amd64", "amd64": "amd64", "arm64": "arm64", "aarch64": "arm64"}[platform.machine().lower()]
name = f"hanasand-{os_name}-{cpu}" + (".exe" if os_name == "windows" else "")
versions = json.loads(Path("candidates/index.json").read_text())
if not versions:
    raise SystemExit("No candidates")
for version, files in versions.items():
    exe = Path("candidates", version, name).resolve()
    if hashlib.sha256(exe.read_bytes()).hexdigest() != files[name]:
        raise SystemExit("Checksum mismatch")
    if subprocess.check_output([exe, "--version"], text=True, timeout=15).strip() != version:
        raise SystemExit("Version mismatch")
    subprocess.run([exe, "--help"], check=True, stdout=subprocess.DEVNULL, timeout=15)
    if os_name == "windows":
        from windows_fixture import exercise
        exercise(exe)
    else:
        subprocess.run([sys.executable, "scripts/offline-smoke.py", exe], check=True, timeout=90)
    print(version, name, "passed", flush=True)
