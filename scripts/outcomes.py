"""Read existing results only. No inference, replays or network calls."""
import json
import sys
from pathlib import Path


def read(folder):
    folder = Path(folder)
    summary = json.loads((folder / 'summary.json').read_text())
    rows = [json.loads(line) for line in (folder / 'metrics.jsonl').read_text().splitlines()]
    cases = {r['case']: r for r in rows}
    if not (len(cases) == len(rows) == len(summary['cases']) == summary['attempts'] == summary['total'] == 10
            and set(cases) == set(summary['cases'])
            and all(r['sha256'] == summary['sha256'] and r['suite'] == summary['suite']
                    and type(r['passed']) is bool for r in rows)
            and summary['passed'] == sum(r['passed'] for r in rows)
            and set(summary['failed']) == {k for k, r in cases.items() if not r['passed']}
            and summary['false_successes'] == sum(r['false_success'] for r in rows)):
        raise ValueError('Incomplete or inconsistent ten-case evidence')
    return summary, cases


def compare(before, after):
    a, old = read(before)
    b, new = read(after)
    if a['suite'] != b['suite'] or old.keys() != new.keys() or a['sha256'] == b['sha256']:
        raise ValueError('Expected matching tasks and suite on distinct binaries')
    return dict(versions=[a['version'], b['version']], passed=[a['passed'], b['passed']],
                improved=sorted(k for k in old if new[k]['passed'] and not old[k]['passed']),
                regressed=sorted(k for k in old if old[k]['passed'] and not new[k]['passed']),
                false_successes=[a['false_successes'], b['false_successes']],
                first_tool_ms=[a['first_tool_ms'], b['first_tool_ms']])


if __name__ == '__main__':
    print(json.dumps(compare(*sys.argv[1:]), indent=2))
