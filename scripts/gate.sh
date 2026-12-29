#!/bin/sh
set -eu
out=$(cd "$1" && pwd)
shift
test "$#" -gt 0
for version in "$@"; do
    case "$version" in
        0.1.10[7-9]|0.1.11[0-5]) continue ;;
    esac
    bun scripts/inference-host.mjs --check
    break
done
cargo test --locked --quiet
cargo build --locked
python3 scripts/regression.py "${CARGO_TARGET_DIR:-target}/debug/hanasand"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
(
    set -e
git archive HEAD .github/workflows/candidates.yml scripts/candidate.py scripts/offline-smoke.py scripts/windows_fixture.py | tar -xf - -C "$tmp"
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
# The Apple silicon release host tests both architectures before upload.
# Other hosts use the two hosted Mac jobs in the candidate workflow.
if [ "$(uname -s)-$(uname -m)" = Darwin-arm64 ]; then
    for v in "$@"; do
        for cpu in arm64 amd64; do
            exe="$tmp/candidates/$v/hanasand-darwin-$cpu"
            test "$("$exe" --version)" = "$v"
            python3 scripts/offline-smoke.py "$exe"
            echo "macOS $v $cpu passed"
        done
    done
    python3 - <<'END'
from pathlib import Path
f=Path('.github/workflows/candidates.yml')
f.write_text(f.read_text().replace("macos-15, macos-15-intel, ", ""))
END
fi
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
        cp candidates/index.json "$tmp/native.json"
        exit 0
    fi
    sleep 5
done
exit 1

) > "$out/native.log" 2>&1 &
native_pid=$!
live_status=0
for version in "$@"; do
    case "$version" in
        0.1.10[7-9]|0.1.11[0-5]) continue ;;
    esac
    python3 -B scripts/reliability.py "$out" "$version" || live_status=1
done
wait "$native_pid" || { echo "Native checks failed. See $out/native.log" >&2; exit 1; }
test "$live_status" -eq 0
cp "$tmp/native.json" "$out/native-verified.json"
