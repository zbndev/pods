#!/usr/bin/env bash
# Writes the licence texts of the third-party crates linked into pods; --check and --verify only compare.
set -euo pipefail
umask 022
export LC_ALL=C
script_dir=$(dirname -- "${BASH_SOURCE[0]}")
here=$(cd -- "$script_dir" && pwd -P)
root=$(dirname -- "$here")
lock="$root/Cargo.lock"
output="$here/third-party-licenses.txt"
targets=(x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu)
digest_line=3
verify=0

fail() {
    printf 'pods third-party licences: %s\n' "$*" >&2
    exit 1
}

# Sample input: the lines name = "aes", version = "0.9.4" and source = "registry+https://..." of one [[package]].
registry_packages() {
    local line name='' version=''
    while IFS= read -r line; do
        case $line in
            'name = "'*) name=${line#name = \"}; name=${name%\"} ;;
            'version = "'*) version=${line#version = \"}; version=${version%\"} ;;
            'source = "registry+'*) printf '%s %s\n' "$name" "$version" ;;
        esac
    done < "$lock"
}

registry_digest() {
    local digest
    digest=$(registry_packages | sort | sha256sum) || fail "could not compute registry digest for $lock"
    printf '%s\n' "${digest%% *}"
}

if (($# > 1)); then
    fail "unexpected argument: $2; usage: third-party-licenses.sh [--check | --verify]"
fi
if (($# == 1)); then
    case $1 in
        --check)
            [[ -f $output ]] || fail "missing $output"
            [[ -f $lock ]] || fail "missing $lock"
            recorded=$(sed -n "${digest_line}p" "$output")
            digest=$(registry_digest)
            [[ $recorded == "Cargo.lock registry digest: $digest" ]] ||
                fail "$output is stale for $lock; run packaging/third-party-licenses.sh"
            exit 0
            ;;
        --verify) verify=1 ;;
        *) fail "unexpected argument: $1; usage: third-party-licenses.sh [--check | --verify]" ;;
    esac
fi

linked_crates() {
    local target
    for target in "${targets[@]}"; do
        (cd -- "$root" && cargo tree --locked -p pods -e normal,no-proc-macro --target "$target" --prefix none --format '{p}|{l}') ||
            fail "cargo tree failed for $target"
    done
}

# Sample input: aes v0.9.4|MIT OR Apache-2.0, serde v1.0.229|MIT OR Apache-2.0 (*), pods-core v0.0.0 (/path/crates/core)|MIT
third_party_crates() {
    local line package crate_path
    while IFS= read -r line; do
        [[ -n $line ]] || continue
        line=${line% (\*)}
        package=${line%%|*}
        case $package in
            # Workspace members live directly under crates/ and are covered by the repository LICENSE.
            *" (/"*")")
                crate_path=${package#*" ("}
                crate_path=${crate_path%")"}
                [[ ${crate_path%/*} == "$root/crates" ]] ||
                    fail "unsupported crate source: $package"
                ;;
            *' ('*) fail "unsupported crate source: $package" ;;
            *) printf '%s\n' "$line" ;;
        esac
    done <<< "$1" | sort -u
}

# Sample input: "manifest_path":"/home/u/.cargo/registry/src/index.crates.io-x/aes-0.9.4/Cargo.toml"
manifest_paths() {
    (cd -- "$root" && cargo metadata --locked --format-version 1) | grep -o '"manifest_path":"[^"]*"' | cut -d'"' -f4
}

crate_dir() {
    local name=$1 version=$2 path
    while IFS= read -r path; do
        if [[ $path == */"$name-$version"/Cargo.toml ]]; then
            printf '%s\n' "${path%/*}"
            return
        fi
    done <<< "$manifests"
    fail "no source directory for $name $version"
}

licence_files() {
    local dir=$1 file
    # Called only through a command substitution, so these options stay local to it.
    shopt -s nocaseglob nullglob
    for file in "$dir"/{licen[cs]e,copying,copyright,unlicense,notice}*; do
        if [[ -f $file ]]; then printf '%s\n' "$file"; fi
    done | sort -u || fail "could not list licence files in $dir"
}

write_crate() {
    local name=$1 version=$2 expression=$3 dir files file found=0
    dir=$(crate_dir "$name" "$version")
    files=$(licence_files "$dir")
    printf '\n================================================================\n'
    printf '%s %s (%s)\n' "$name" "$version" "$expression"
    printf '================================================================\n'
    while IFS= read -r file; do
        [[ -n $file ]] || continue
        found=1
        printf '\n----- %s -----\n\n' "${file##*/}"
        cat -- "$file"
    done <<< "$files"
    ((found)) || fail "no licence file in $dir"
}

tree=$(linked_crates)
crates=$(third_party_crates "$tree")
[[ -n $crates ]] || fail 'cargo tree listed no crates'
manifests=$(manifest_paths) || fail "cargo metadata failed or listed no manifest paths for $root"
[[ -n $manifests ]] || fail "cargo metadata listed no manifest paths for $root"
digest=$(registry_digest)
crate_count=$(grep -c . <<< "$crates")
scratch=$(mktemp "$here/.third-party-licenses.XXXXXX")
trap '[[ $scratch == "$here"/.third-party-licenses.* ]] && rm -f -- "$scratch"' EXIT
{
    printf 'Licence texts of the third-party crates linked into the pods binary.\n'
    printf 'Generated by packaging/third-party-licenses.sh from Cargo.lock; do not edit.\n'
    printf 'Cargo.lock registry digest: %s\n' "$digest"
    # Sample input: aes v0.9.4|MIT OR Apache-2.0
    while IFS='|' read -r package expression; do
        name=${package% v*}
        version=${package##* v}
        write_crate "$name" "$version" "$expression"
    done <<< "$crates"
} > "$scratch"
if ((verify)); then
    [[ -f $output ]] || fail "missing $output"
    cmp -s -- "$scratch" "$output" ||
        fail "$output does not match a fresh generation from $lock; run packaging/third-party-licenses.sh"
    printf 'verified %s crates in %s\n' "$crate_count" "$output"
    exit 0
fi
mv -f -- "$scratch" "$output"
printf 'wrote %s crates to %s\n' "$crate_count" "$output"
