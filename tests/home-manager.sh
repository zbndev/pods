#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

nix_flake() {
    nix --extra-experimental-features 'nix-command flakes' --option allow-import-from-derivation false "$@"
}

flake="path:$PWD"
if [[ ! -f flake.lock ]]; then
    printf 'FAIL flake.lock is missing\n' >&2
    exit 1
fi
nix_flake flake metadata --no-update-lock-file "$flake" > /dev/null
printf 'PASS flake.lock is current\n'

status=0
for gnome in false true; do
    for plasma in false true; do
        pair="gnomeExtension.enable=$gnome plasmaWidget.enable=$plasma"
        if nix-instantiate --eval --strict --option allow-import-from-derivation false \
            --arg gnome "$gnome" --arg plasma "$plasma" tests/home-manager.nix > /dev/null; then
            printf 'PASS %s\n' "$pair"
        else
            printf 'FAIL %s\n' "$pair" >&2
            status=1
        fi
    done
done
[[ $status -eq 0 ]] || exit "$status"

for override in false true; do
    evaluated=$(nix-instantiate --extra-experimental-features 'nix-command flakes' \
        --eval --strict --option allow-import-from-derivation false \
        --arg gnome false --arg plasma false --arg overridePackage "$override" \
        --arg podsFlake 'builtins.getFlake ("path:" + toString ./.)' tests/home-manager.nix)
    if [[ $evaluated != true ]]; then
        printf 'FAIL flake evaluation (package override=%s): expected true, got %s\n' "$override" "$evaluated" >&2
        exit 1
    fi
done
printf 'PASS flake packages, overlay, and Home Manager default and override\n'

nix_flake build --no-update-lock-file --no-link --option sandbox false "$flake#pods"
printf 'PASS nix build pods (including install checks)\n'

version=$(nix_flake eval --impure --raw --expr '(builtins.fromTOML (builtins.readFile ./crates/daemon/Cargo.toml)).package.version')
actual=$(nix_flake run --no-update-lock-file --option sandbox false "$flake" -- --version)
if [[ $actual != "pods $version" ]]; then
    printf 'FAIL nix run -- --version: expected %s, got %s\n' "pods $version" "$actual" >&2
    exit 1
fi
printf 'PASS nix run -- --version: %s\n' "$actual"
