#!/bin/sh
set -eu
version=${1:?Usage: scripts/package.sh VERSION OUTPUT_DIR}
output=${2:?Specify a public directory}
printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || exit 1
mkdir -p "$output/cli-releases"
output=$(cd "$output" && pwd)
cd "$(dirname "$0")/.."
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/assets"
echo "s/@VERSION@/$version/g" > "$stage/render"
for os in darwin linux windows; do
    for arch in arm64 amd64; do
        name=hanasand-$os-$arch
        if [ "$os" = windows ]; then name=$name.exe; fi
        file="$stage/assets/$name"
        echo "Building $name"
        CGO_ENABLED=0 GOOS="$os" GOARCH="$arch" go build -buildvcs=false -trimpath \
            -ldflags "-s -w -X main.version=$version" -o "$file" .
        if command -v sha256sum >/dev/null; then
            digest=$(sha256sum < "$file")
        else
            digest=$(shasum -a 256 < "$file")
        fi
        echo "s/@$os-$arch@/${digest%% *}/g" >> "$stage/render"
    done
done
for installer in install.sh install.ps1; do
    sed -f "$stage/render" "$installer" > "$stage/$installer"
done
mkdir -p "$output/cli-releases/$version"
cp "$stage/assets/"* "$output/cli-releases/$version/"
cp "$stage/install.sh" "$stage/install.ps1" "$output/"
