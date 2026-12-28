#!/bin/sh
set -eu
out=$(cd "$1" && pwd)
shift
test "$#" -gt 0
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
git archive HEAD .github/workflows/candidates.yml scripts/candidate.py scripts/offline-smoke.py | tar -xf - -C "$tmp"
python3 - "$out" "$tmp" "$@" <<'END'
from pathlib import Path
import shutil, hashlib, json, sys, re
root=Path(sys.argv[1])/'cli-releases'
dest=Path(sys.argv[2])/'candidates'
index={}
for v in sys.argv[3:]:
    if not re.fullmatch(r'\d+\.\d+\.\d+', v):
        raise ValueError(v)
    shutil.copytree(root/v,dest/v)
    index[v]={f.name:hashlib.sha256(f.read_bytes()).hexdigest() for f in (dest/v).iterdir()}
    if len(index[v])!=6:
        raise ValueError(v)
(dest/'index.json').write_text(json.dumps(index))
END
repo=hanasandcom/cli
branch=candidate-$(date +%s)-$$
cd "$tmp"
git init -q -b "$branch"
git add .
git config user.name 'Hanasand release checks'
git config user.email 'actions@users.noreply.github.com'
git commit -qm "Native checks for $*"
git push "https://github.com/$repo.git" "HEAD:refs/heads/$branch"
sha=$(git rev-parse HEAD)
for i in $(seq 1 36); do
    id=$(gh run list -R "$repo" --commit "$sha" --json databaseId --jq '.[0].databaseId // empty' 2>/dev/null || true)
    if [ -n "$id" ]; then
        gh run watch "$id" -R "$repo" --interval 10 --exit-status
        for v in "$@"; do diff -qr "candidates/$v" "$out/cli-releases/$v"; done
        cp candidates/index.json "$out/native-verified.json"
        exit 0
    fi
    sleep 5
done
exit 1
