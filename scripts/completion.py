"""Compare existing five-release rotations. Never launch a client or model."""
import json
import sys
from pathlib import Path

from outcomes import read

CONTEXT = ('reference_', 'decision_', 'switch_', 'confirmation_')
TIMED = ('read_', 'live_status_')


def load_cycle(folders):
    suite = None
    rows = {}
    versions = set()
    binaries = set()
    for folder in folders:
        summary, cases = read(folder)
        if suite is None:
            suite = summary['suite']
        if (summary['suite'] != suite or rows.keys() & cases.keys()
                or summary['version'] in versions or summary['sha256'] in binaries):
            raise ValueError('Mixed suite or duplicate rotation evidence')
        rows.update(cases)
        versions.add(summary['version'])
        binaries.add(summary['sha256'])
    if len(versions) != 5 or len(rows) != 50:
        raise ValueError('Supply five complete disjoint ten-case rotations')
    return suite, rows


def metrics(rows):
    buckets = {'engineering': [], 'context': [], 'timed': []}
    for name, row in rows.items():
        kind = 'timed' if name.startswith(TIMED) else 'context' if name.startswith(CONTEXT) else 'engineering'
        buckets[kind].append(row)
    if {k: len(v) for k,v in buckets.items()} != {'engineering':20, 'context':20, 'timed':10}:
        raise ValueError('Unexpected case distribution')
    return dict(passed={k:sum(r['passed'] for r in subset) for k,subset in buckets.items()},
                total=len(rows), false_successes=sum(r['false_success'] for r in rows.values()),
                within_two_seconds=sum(type(r.get('first_tool_ms')) is int and
                                       0 <= r['first_tool_ms'] < 2000 for r in buckets['timed']))


def compare_cycles(before, after):
    a, old = load_cycle(before)
    b, new = load_cycle(after)
    if (a != b or old.keys() != new.keys()
            or {v['sha256'] for v in old.values()} & {v['sha256'] for v in new.values()}):
        raise ValueError('Expected distinct binaries running the same suite and cases')
    return dict(before=metrics(old), after=metrics(new),
                improved=sorted(k for k in new if new[k]['passed'] and not old[k]['passed']),
                regressed=sorted(k for k in new if old[k]['passed'] and not new[k]['passed']),
                unresolved=sorted(k for k in new if not new[k]['passed'] and not old[k]['passed']))


if __name__ == '__main__':
    paths = [Path(p) for p in sys.argv[1:]]
    print(json.dumps(compare_cycles(paths[:5],paths[5:]),indent=2))
