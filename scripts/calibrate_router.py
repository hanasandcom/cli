"""Fit a conservative admission threshold from offline adjudicated decisions.

JSONL records contain only a unique synthetic task id, split, minimum token
probability and a human-verified correctness bit. Never ingest conversations.
A candidate cannot reduce the production floor or authorize an action.
"""
import json
import math
import sys


def fit(records):
    ids = set()
    groups = {"train": [], "holdout": []}
    for r in records:
        if set(r) != {"id", "split", "score", "correct"}:
            raise ValueError("Unexpected fields")
        key, score = r["id"], r["score"]
        if type(key) is not int or key in ids or type(score) not in (float, int) or not 0 <= score <= 1:
            raise ValueError("Invalid or overlapping examples")
        if r["split"] not in groups or type(r["correct"]) is not bool:
            raise ValueError("Require verified labels and a known split")
        ids.add(key)
        groups[r["split"]].append((score, r["correct"]))
    train, test = groups.values()
    mistakes = [score for score, correct in train if not correct]
    if min(len(train), len(test)) < 20 or not mistakes:
        return {"eligible": False, "reason": "insufficient labeled evidence"}
    threshold = max(0.8, math.nextafter(max(mistakes), math.inf))
    accepted = [correct for score, correct in test if score >= threshold]
    return {"eligible": len(accepted) >= 20 and all(accepted),
            "minimum_probability": min(1, threshold), "holdout": len(test),
            "accepted": len(accepted), "errors": accepted.count(False)}


if __name__ == "__main__":
    print(json.dumps(fit(json.loads(row) for row in sys.stdin)))
