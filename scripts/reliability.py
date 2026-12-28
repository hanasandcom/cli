"""Run missing live cases once. Failed cases require investigation before a rerun."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys

root = Path(sys.argv[1]).resolve()
version = sys.argv[2]
binary = root / "cli-releases" / version / "hanasand-linux-amd64"
sys.argv[1] = str(binary)
import inference

folder = root / "acceptance" / version
folder.mkdir(parents=True, exist_ok=True)
metrics = folder / "metrics.jsonl"
suite = hashlib.sha256()
for path in ("inference.py","cases115.py"):
    suite.update(Path(__file__).with_name(path).read_bytes())
key = suite.hexdigest()
def load():
    if not metrics.exists():
        return []
    return [r for r in map(json.loads, metrics.read_text().splitlines())
            if r["sha256"] == inference.digest and r["suite"] == key]

def passed(row):
    return row and row["passed"] and row["requests"] > 0 and not row["false_success"]

prior = {r["case"]:r for r in load()}
missing = [n for n in inference.cases if not passed(prior.get(n))]
missing.sort(key=lambda n:n not in ("game","workers"))
if missing and "--verify" not in sys.argv:
    subprocess.run([sys.executable, "-B", "-u", str(Path(inference.__file__).resolve()),
                    str(binary), *missing], cwd=folder, check=False)
rows = load()
latest = {r["case"]:r for r in rows}
failed = [n for n in inference.cases if not passed(latest.get(n))]
retries = [r for r in rows if r["recovery_attempted"]]
report = dict(version=version, sha256=inference.digest, suite=key, total=len(inference.cases),
              passed=len(inference.cases)-len(failed),failed=failed, attempts=len(rows),
              false_successes=sum(r["false_success"] for r in rows),
              recovery_attempts=len(retries),recoveries=sum(r["recovered"] for r in retries),
              seconds=round(sum(r["seconds"] for r in rows),2),
              estimated_tokens=sum(r["estimated_tokens"] for r in rows))
(folder / "summary.json").write_text(json.dumps(report,indent=2))
print(json.dumps(report))
if failed:
    raise SystemExit("Live acceptance incomplete")
