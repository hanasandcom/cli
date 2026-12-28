#!/bin/sh
set -eu
version=${1:?Usage: scripts/package.sh VERSION OUTPUT_DIR}
output=${2:?Specify a public directory}
printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || exit 1
mkdir -p "$output/cli-releases"
output=$(cd "$output" && pwd)
cd "$(dirname "$0")/.."
grep -Fxq "version = \"$version\"" Cargo.toml || { echo 'Version must match Cargo.toml' >&2; exit 1; }
llvm_bin=${LLVM_BIN:-$(brew --prefix llvm)/bin}
export AR_aarch64_unknown_linux_musl="$llvm_bin/llvm-ar" AR_x86_64_unknown_linux_musl="$llvm_bin/llvm-ar"
export AR_aarch64_pc_windows_gnullvm=aarch64-w64-mingw32-ar AR_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-ar
export CC_aarch64_unknown_linux_musl="$llvm_bin/clang" CC_x86_64_unknown_linux_musl="$llvm_bin/clang"
export CFLAGS_aarch64_unknown_linux_musl="-target aarch64-linux-musl -ffreestanding"
export CFLAGS_x86_64_unknown_linux_musl="-target x86_64-linux-musl -ffreestanding -nostdlibinc -DRING_CORE_NOSTDLIBINC=1"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CC_aarch64_pc_windows_gnullvm=aarch64-w64-mingw32-clang
export CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang
export CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_LINKER=aarch64-w64-mingw32-clang
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
stage=$(mktemp -d)
manifest=
trap 'rm -rf "$stage"; if [ -n "$manifest" ]; then rm -f "$manifest"; fi' EXIT
printf '{"version":"%s","assets":{' "$version" > "$stage/latest.json"
separator=""
mkdir "$stage/assets"
echo "s/@VERSION@/$version/g" > "$stage/render"
for os in darwin linux windows; do
    for arch in arm64 amd64; do
        name=hanasand-$os-$arch
        if [ "$os" = windows ]; then name=$name.exe; fi
        file="$stage/assets/$name"
        echo "Building $name"
        if [ "$arch" = arm64 ]; then cpu=aarch64; else cpu=x86_64; fi
        bin=hanasand
        case "$os" in
            darwin) target=$cpu-apple-darwin ;;
            linux) target=$cpu-unknown-linux-musl ;;
            windows) target=$cpu-pc-windows-gnullvm; bin=hanasand.exe ;;
        esac
        if [ "$os" = windows ]; then
            # Prefer the static archive over the import library in LLVM-MinGW.
            static="$stage/static-$cpu"
            mkdir "$static"
            cp "$("$cpu-w64-mingw32-clang" -print-file-name=libunwind.a)" "$static/libunwind.a"
            cargo rustc --locked --release --target "$target" --bin hanasand -- -L "native=$static" -C link-arg=-static
            "$llvm_bin/llvm-objdump" -p "${CARGO_TARGET_DIR:-target}/$target/release/$bin" > "$stage/imports"
            grep -qi 'DLL Name: kernel32.dll' "$stage/imports"
            if grep -Ei 'DLL Name: (lib|vcruntime|msvcp)' "$stage/imports"; then
                echo "Unexpected Windows runtime dependency" >&2
                exit 1
            fi
        else
            cargo build --locked --release --target "$target"
        fi
        cp "${CARGO_TARGET_DIR:-target}/$target/release/$bin" "$file"
        if [ "$os" = linux ]; then
            "$llvm_bin/llvm-readelf" -l -d "$file" > "$stage/elf"
            if grep -Eq 'INTERP|NEEDED' "$stage/elf"; then
                echo "Linux binaries must run without a dynamic loader or shared libraries" >&2
                exit 1
            fi
        fi
        if command -v sha256sum >/dev/null; then
            digest=$(sha256sum < "$file")
        else
            digest=$(shasum -a 256 < "$file")
        fi
        size=$(wc -c < "$file")
        printf '%s"%s":{"sha256":"%s","size":%d}' "$separator" "$name" "${digest%% *}" "$size" >> "$stage/latest.json"
        separator=,
        echo "s/@$os-$arch@/${digest%% *}/g" >> "$stage/render"
    done
done
for installer in install.sh install.ps1; do
    sed -f "$stage/render" "$installer" > "$stage/$installer"
done
mkdir -p "$output/cli-releases/$version"
cp "$stage/assets/"* "$output/cli-releases/$version/"
cp "$stage/install.sh" "$stage/install.ps1" "$output/"
printf '},"history":' >> "$stage/latest.json"
cat releases.json >> "$stage/latest.json"
printf '}\n' >> "$stage/latest.json"
manifest=$(mktemp "$output/cli-releases/.latest.XXXXXXXX")
cp "$stage/latest.json" "$manifest"
chmod 644 "$manifest"
mv -f "$manifest" "$output/cli-releases/latest.json"
python3 scripts/package-nix.py "$output"
