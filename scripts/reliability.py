"""Run only the ten cases assigned to this release."""
import hashlib
import platform
import re
import os
import uuid
import signal
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
from pathlib import Path
import subprocess
import sys

if len(sys.argv) < 3 or sys.argv[3:] not in ([], ["--verify"]):
    raise SystemExit("Only the 10-case release rotation is allowed. Usage: reliability.py PUBLIC_DIR VERSION [--verify]")
root = Path(sys.argv[1]).resolve()
version = sys.argv[2]
arch = "arm64" if platform.machine().lower() in ("arm64", "aarch64") else "amd64"
binary = root / "cli-releases" / version / f"hanasand-linux-{arch}"
sys.argv[1] = str(binary)
import inference

folder = root / "acceptance" / version
folder.mkdir(parents=True, exist_ok=True)
metrics = folder / "metrics.jsonl"
key = inference.suite
def load():
    if not metrics.exists():
        return []
    return [r for r in map(json.loads, metrics.read_text().splitlines())
            if r["sha256"] == inference.digest and r["suite"] == key]

def passed(row):
    if not row or not row["passed"] or row["requests"] <= 0 or row["false_success"]:
        return False
    if row["case"].startswith("explain_"):
        return (row["requests"] == 1 and row.get("served_model") == "hanasand-compact"
                and row.get("unnecessary_actions") == 0 and row.get("first_response_correct") is True
                and (row.get("decode_tps") or 0) > 0)
    if row["case"].startswith("live_status_") or row["case"].startswith("read_"):
        return (row["requests"] == 1 and row.get("first_response_correct") is True
                and row.get("unnecessary_actions") == 0 and row.get("blocked_actions") == 0
                and type(row.get("first_tool_ms")) is int and 0 <= row["first_tool_ms"] < 2000)
    return True

from rotation import release_cases
missing = release_cases(inference.cases, version)
if len(missing) != 10:
    raise SystemExit("Expected exactly 10 release cases")

if "--verify" not in sys.argv:
    if version == '0.1.232':
        raise SystemExit("The ten requests for 232 were reserved by the paired generation benchmark.")
    if metrics.exists():
        raise SystemExit("Existing rotation. Use --verify to inspect results without new requests.")
    # Check the local runner before consuming the one permitted rotation.
    try:
        subprocess.run(["docker", "info"], check=True, timeout=15,
                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    except (OSError, subprocess.SubprocessError) as exc:
        raise SystemExit("Docker unavailable. Restore Docker before starting the rotation.") from exc
    try:
        (folder / "rotation.started").touch(exist_ok=False)
    except FileExistsError:
        raise SystemExit("Rotation already started. No additional live requests allowed.")
    batch = uuid.uuid4().hex
    batch_start = time.monotonic()
    deadline = time.monotonic() + 60
    def run_case(name):
        container = "cli-check-" + uuid.uuid4().hex
        record = folder / (container + ".jsonl")
        raw = folder / (name + ".raw")
        raw.unlink(missing_ok=True)
        start = time.monotonic()
        with (folder / f"{name}.runner.log").open("w") as log:
            try:
                result = subprocess.Popen(
                    [sys.executable, "-B", "-u", str(Path(inference.__file__).resolve()),
                     str(binary), name], cwd=folder, stdout=log, stderr=subprocess.STDOUT,
                    env=dict(os.environ, HANASAND_CASE_CONTAINER=container, HANASAND_CASE_METRICS=str(record)),
                    start_new_session=True)
                result.wait(timeout=max(0, deadline - time.monotonic()))
                if record.exists():
                    row = json.loads(record.read_text())
                    record.unlink()
                    if row["case"] == name and row["sha256"] == inference.digest and row["suite"] == key:
                        row["passed"] &= result.returncode == 0
                        return row
                reason = "runner failed"
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(result.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                result.wait()
                print("Timed out after 60s", file=log)
                try:
                    subprocess.run(["docker", "rm", "-f", container], stdout=log,
                                   stderr=subprocess.STDOUT, timeout=5)
                except subprocess.TimeoutExpired:
                    print("Cleanup timed out", file=log)
                record.unlink(missing_ok=True)
                reason = "timeout"
            output = raw.read_text(errors="replace") if raw.exists() else ""
            calls = re.findall(r"INFERENCE\s+(\d+)\s+(\d+)", output)
            rounds = len(re.findall(r"(?m)^VERIFY ", output))
            return dict(case=name, suite=key, sha256=inference.digest, passed=False,
                        verification_rounds=rounds,
                        seconds=60 if reason == "timeout" else round(time.monotonic()-start, 2),
                        false_success=False, recovery_attempted=False, recovered=False,
                        blocked_actions=output.count("HANASAND_ACTION_PREVENTED"),requests=len(calls), estimated_tokens=sum(int(a)+int(b) for a,b in calls)//4, failure=reason)

    print(f"Running {len(missing)} live cases (60s total)", flush=True)
    with ThreadPoolExecutor(max_workers=len(missing)) as pool:
        with metrics.open("a") as f:
            # Reserve a single paired benchmark slot after the ordinary batch.
            def results():
                jobs = [pool.submit(run_case,n) for n in missing if not n.startswith("q4_")]
                for task in as_completed(jobs):
                    yield task.result()
                for n in missing:
                    if n.startswith("q4_"):
                        yield run_case(n)
            for row in results():
                row["batch"] = batch
                row["finished_at"] = round(time.monotonic() - batch_start, 3)
                f.write(json.dumps(row) + "\n")
                f.flush()
rows = load()
batch = rows[-1].get("batch") if rows else None
rows = [r for r in rows if batch and r.get("batch") == batch]
latest = {r["case"]:r for r in rows if r["finished_at"] < 60}
failed = [n for n in missing if not passed(latest.get(n))]
retries = [r for r in rows if r["recovery_attempted"]]
report = dict(batch=batch, elapsed=max((r["finished_at"] for r in rows), default=0), version=version, sha256=inference.digest, suite=key, cases=missing, total=len(missing),
              passed=len(missing)-len(failed),failed=failed, attempts=len(rows),
              first_tool_ms={r["case"]:r.get("first_tool_ms") for r in rows
                             if r["case"].startswith("live_status_") or r["case"].startswith("read_")},
              false_successes=sum(r["false_success"] for r in rows),
              blocked_actions=sum(r.get("blocked_actions",0) for r in rows), recovery_attempts=len(retries),recoveries=sum(r["recovered"] for r in retries),
              seconds=round(sum(r["seconds"] for r in rows),2),
              estimated_tokens=sum(r["estimated_tokens"] for r in rows))
(folder / "summary.json").write_text(json.dumps(report,indent=2))
print(f"{report['passed']}/{report['total']} live cases passed. Details in {folder}")
if failed:
    raise SystemExit("Live acceptance incomplete")
