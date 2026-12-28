#!/bin/sh
# Run inside a disposable Nix container with the generated public tree at /release.
set -eu
case "$(uname -m)" in
    x86_64) arch=amd64 ;;
    aarch64) arch=arm64 ;;
    *) exit 1 ;;
esac
version=${1:?version}
mkdir /empty /minimal
cp "/release/cli-releases/$version/hanasand-linux-$arch" /empty/hanasand
test "$(chroot /empty /hanasand --version)" = "$version"
for cmd in ln mkdir mktemp cp mv sha256sum chmod rm tail uname nix-prefetch-url sh; do
    ln -s "$(command -v "$cmd")" "/minimal/$cmd"
done
# Keep the generated hashes but use the mounted packages without networking.
while IFS= read -r line; do
    case "$line" in
        *'url="https://hanasand.com/cli-releases/'*) printf '    url="file:///release/cli-releases/%s/hanasand-linux-%s"\n' "$version" "$arch" ;;
        *) printf '%s\n' "$line" ;;
    esac
done < /release/install.sh > /tmp/install.sh
PATH=/minimal
export PATH
sh /tmp/install.sh
test "$("$HOME/.local/bin/hanasand" --version)" = "$version"
test "$("$HOME/.local/bin/chat" --version)" = "$version"

# NixOS with a managed shell profile. Keep the profile unchanged and make
# both names usable from the calling shell without starting a login shell.
mkdir -p /etc
: > /etc/NIXOS
HOME=/managed
SHELL=/bin/bash
export HOME SHELL
mkdir -p "$HOME"
printf 'managed\n' > /tmp/profile
ln -s /tmp/profile "$HOME/.bashrc"
sh "$(nix-prefetch-url --print-path file:///tmp/install.sh | tail -n 1)" && export PATH="$HOME/.local/bin:$PATH"
test -L "$HOME/.bashrc"
test "$(tail -n 1 /tmp/profile)" = managed
test "$(hanasand --version)" = "$version"
test "$(chat --version)" = "$version"
