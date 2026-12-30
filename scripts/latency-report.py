"""Read one sealed rotation offline. Never send another request."""
import json
import statistics
import sys
from pathlib import Path

def summarize(folder):
    summary = json.loads((folder / "summary.json").read_text())
    rows = [json.loads(line) for line in (folder / "metrics.jsonl").read_text().splitlines()]
    if len(rows)!=10 or len({r["case"] for r in rows})!=10 or any(
            r["requests"]!=1 or any(r.get(k)!=summary[k] for k in ("batch","suite","sha256"))
            for r in rows):
        raise ValueError("Incomplete or inconsistent ten-case rotation")
    if summary["attempts"] != 10 or summary["passed"] != sum(bool(r["passed"]) for r in rows):
        raise ValueError("Attempt or pass count mismatch")
    first = [r["first_delta_ms"] for r in rows if r.get("first_delta_ms") is not None]
    tools = {r["case"]:r.get("first_tool_ms") for r in rows if r["case"].startswith(("read_","live_status_"))}
    # Keep the one-user benchmark distinct from mixed, concurrent production turns.
    isolated = [{k:r.get(k) for k in ("served_model","generated_tokens","decode_tps","passed")}
                for r in rows if r["case"].startswith("q4_")]
    rates = {}
    for r in rows:
        if (r.get("generated_tokens") or 0)>=2 and (r.get("decode_tps") or 0)>0 and r.get("served_model"):
            rates.setdefault(r["served_model"],[]).append(r["decode_tps"])
    def within(values,limit):
        return sum(type(ms) in (int,float) and 0<=ms<limit for ms in values)
    return dict(isolated=isolated,
                failed_cases=[r["case"] for r in rows if not r["passed"]],
                tool_deadline_met=len(tools)==2 and within(tools.values(),2000)==2,
                text_under_500ms=within(first,500), tools_under_250ms=within(tools.values(),250),
                tools_under_2s=within(tools.values(),2000), slowest_text_ms=max(first,default=None),
                version=summary["version"], passed=summary["passed"], first_tool_ms=tools,
                first_text_samples=len(first), first_text_median_ms=statistics.median(first) if first else None,
                decode_tps={name:dict(samples=len(values),median=statistics.median(values)) for name,values in rates.items()})

if __name__ == "__main__":
    print(json.dumps(summarize(Path(sys.argv[1])), indent=2))
