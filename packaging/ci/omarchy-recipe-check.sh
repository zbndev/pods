#!/usr/bin/env bash
# Builds the Omarchy recipe in packaging/omarchy/pods against a local bundle and checks the package on Omarchy's channels.
set -euo pipefail

usage() {
    cat >&2 <<'USAGE'
Usage: packaging/ci/omarchy-recipe-check.sh BUNDLE.tar.zst OMARCHY_PKGS_CHECKOUT

  BUNDLE.tar.zst          an x86_64 bundle from packaging/package.sh or the Release workflow
  OMARCHY_PKGS_CHECKOUT   Omarchy's package repository, for the fast-ring helper and recipe drift check

Needs rootless podman and network access to the Arch and Omarchy mirrors. A person runs it before a tag.
corner: x86_64 only, because no aarch64 container runs on the machines that run this check.
USAGE
}

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
recipe="$root/packaging/omarchy/pods"
image=quay.io/archlinux/archlinux:latest
arch=x86_64
channels=(stable rc edge)
marker=.pods-omarchy-recipe-check
scratch=''
step='Read the arguments'

# Removes the scratch folder after a pass; after a failure it stays for inspection.
finish() {
    local status=$?
    if ((status != 0)); then
        printf 'FAIL %s (exit %s)\n' "$step" "$status" >&2
        if [[ -n $scratch ]]; then printf 'Scratch left for inspection: %s\n' "$scratch" >&2; fi
        return
    fi
    if [[ $scratch == /?* && $scratch == "$scratch_parent"/pods-omarchy-recipe-check.* && -f $scratch/$marker ]]; then
        rm -rf -- "$scratch"
    fi
}
trap finish EXIT

# Sample lines dropped: pkgver=1.0.0, pkgrel=1, and sha256sums_x86_64=('abc' followed by a line 'def').
recipe_wiring() {
    local line in_sums=0
    while IFS= read -r line || [[ -n $line ]]; do
        if ((in_sums)); then
            if [[ $line == *')'* ]]; then in_sums=0; fi
            continue
        fi
        case $line in
            pkgver=* | pkgrel=* | '# sha256sums,'*) continue ;;
            sha256sums=\(* | sha256sums_*=\(*)
                if [[ $line != *')'* ]]; then in_sums=1; fi
                continue
                ;;
        esac
        printf '%s\n' "$line"
    done < "$1"
}

# check_recipe_drift <checkout>: only a stub checkout with no pkgbuilds folder skips the check.
check_recipe_drift() {
    local upstream=$1/pkgbuilds/pods file local_wiring upstream_wiring
    if [[ ! -e $1/pkgbuilds ]]; then
        printf 'SKIP recipe drift check: no %s\n' "$1/pkgbuilds"
        return
    fi
    if [[ ! -d $upstream ]]; then
        printf 'recipe drift: no pods recipe folder at %s; update the Omarchy package checkout\n' "$upstream" >&2
        return 1
    fi
    for file in package-user-setup 90-pods-user-setup.hook test.sh; do
        if ! cmp -s -- "$recipe/$file" "$upstream/$file"; then
            printf 'recipe drift: %s differs between %s and %s\n' "$file" "$recipe" "$upstream" >&2
            return 1
        fi
    done
    local_wiring=$(recipe_wiring "$recipe/PKGBUILD")
    upstream_wiring=$(recipe_wiring "$upstream/PKGBUILD")
    if [[ $local_wiring != "$upstream_wiring" ]]; then
        printf 'recipe drift: PKGBUILD wiring differs between %s and %s\n' "$recipe" "$upstream" >&2
        return 1
    fi
    printf 'PASS %s: %s\n' "$step" "$upstream"
}

# The functions below run inside the containers, sent as text by declare -f.

# build_steps <arch> <pkgrel>: the negative controls first, then the package, in a container with the scratch folder writable.
build_steps() {
    set -euo pipefail
    local arch=$1 pkgrel=$2 version_paths version package listing bad owner
    step='Install the build tools'
    trap 'status=$?; ((status == 0)) || printf "FAIL %s (exit %s)\n" "$step" "$status" >&2' EXIT
    if ! pacman -Syu --needed --noconfirm base-devel minisign > /tmp/pacman.log 2>&1; then
        tail -n 20 /tmp/pacman.log >&2
        return 1
    fi
    useradd -m builder
    mkdir -m 0700 /tmp/keys
    minisign -G -W -p /tmp/keys/recipe.pub -s /tmp/keys/recipe.key > /dev/null
    minisign -G -W -p /tmp/keys/other.pub -s /tmp/keys/other.key > /dev/null
    printf 'PASS %s, two throwaway key pairs made\n' "$step"

    step='Read the bundle version'
    bsdtar -tf /scratch/bundle.tar.zst > /tmp/bundle-files
    # Sample line: pods-linux-x86_64-1.0.0/VERSION
    mapfile -t version_paths < <(grep -E "^pods-linux-$arch-[^/]+/VERSION$" /tmp/bundle-files)
    if ((${#version_paths[@]} != 1)); then
        printf 'bundle: expected one pods-linux-%s-*/VERSION, found %s\n' "$arch" "${#version_paths[@]}" >&2
        return 1
    fi
    version=$(bsdtar -xOf /scratch/bundle.tar.zst "${version_paths[0]}")
    # The recipe's watch takes stable versions only, and pacman forbids a hyphen in pkgver.
    if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ || ${version_paths[0]} != "pods-linux-$arch-$version/VERSION" ]]; then
        printf 'bundle: VERSION %q does not name the folder %s\n' "$version" "${version_paths[0]}" >&2
        return 1
    fi
    printf 'PASS %s: %s\n' "$step" "$version"

    step='Control: an archive changed after signing stops in prepare()'
    stage_recipe tampered /tmp/keys/recipe.key "$version" "$arch"
    printf 'changed after signing\n' >> "/tmp/work/tampered/pods-$version-$arch.tar.zst"
    generate_checksums tampered
    expect_stop_in_prepare tampered 'Signature verification failed'
    printf 'PASS %s\n' "$step"

    step='Control: an archive signed by another key stops in prepare()'
    stage_recipe other-key /tmp/keys/other.key "$version" "$arch"
    generate_checksums other-key
    expect_stop_in_prepare other-key 'key id'
    printf 'PASS %s\n' "$step"

    step='Build the signed archive'
    stage_recipe signed /tmp/keys/recipe.key "$version" "$arch"
    generate_checksums signed
    if ! (cd /tmp/work/signed && runuser -u builder -- makepkg --nodeps --noconfirm) > /tmp/work/signed.log 2>&1; then
        cat /tmp/work/signed.log >&2
        return 1
    fi
    package="/tmp/work/signed/pods-$version-$pkgrel-$arch.pkg.tar.zst"
    mapfile -t listing < <(cd /tmp/work/signed && runuser -u builder -- makepkg --packagelist)
    if [[ ${#listing[@]} != 1 || ${listing[0]} != "$package" || ! -f $package ]]; then
        printf 'makepkg: expected the one package %s, listed: %s\n' "$package" "${listing[*]}" >&2
        return 1
    fi
    printf 'PASS %s: %s\n' "$step" "${package##*/}"

    step='Every entry of the package is owned by root'
    tar --numeric-owner -tvf "$package" > /tmp/package-entries
    bad=0
    # Sample line: -rwxr-xr-x 0/0 15721232 2026-11-29 12:00 usr/bin/pods
    while read -r _ owner _; do
        [[ $owner == 0/0 ]] || bad=$((bad + 1))
    done < /tmp/package-entries
    if ((bad != 0)) || [[ ! -s /tmp/package-entries ]]; then
        grep -v ' 0/0 ' /tmp/package-entries >&2 || true
        printf 'package: %s entries not owned by root in %s\n' "$bad" "${package##*/}" >&2
        return 1
    fi
    mkdir /scratch/out
    cp -- "$package" /scratch/out/
    printf '%s\n' "$version" > /scratch/out/version
    printf 'PASS %s: %s entries\n' "$step" "$(wc -l < /tmp/package-entries)"
    step=''
}

# stage_recipe <name> <signing key> <version> <arch>: the recipe in /tmp/work/<name> with the bundle signed beside it.
stage_recipe() {
    local dir=/tmp/work/$1 key=$2 version=$3 arch=$4
    mkdir -p /tmp/work
    cp -R /scratch/recipe "$dir"
    cp /tmp/keys/recipe.pub "$dir/pods-release.pub"
    sed -i "s/^pkgver=.*/pkgver=$version/" "$dir/PKGBUILD"
    # A file under the recipe's own source name is used as found, so the unchanged source arrays never download.
    cp /scratch/bundle.tar.zst "$dir/pods-$version-$arch.tar.zst"
    minisign -S -s "$key" -m "$dir/pods-$version-$arch.tar.zst" > /dev/null
    # makepkg --geninteg reads every architecture's sources, and only this one exists here.
    printf '\nsource_aarch64=()\n' >> "$dir/PKGBUILD"
    chown -R builder:builder "$dir"
}

# generate_checksums <name>: appends what makepkg --geninteg prints, as updpkgsums does at submit time.
generate_checksums() {
    local dir=/tmp/work/$1 sums
    if ! sums=$(cd "$dir" && runuser -u builder -- makepkg --geninteg 2> "/tmp/work/$1-geninteg.log") ||
        [[ $sums != *sha256sums_x86_64=* ]]; then
        cat "/tmp/work/$1-geninteg.log" >&2
        printf 'makepkg --geninteg: no x86_64 checksums for %s\n' "$1" >&2
        return 1
    fi
    printf '%s\n' "$sums" >> "$dir/PKGBUILD"
}

# expect_stop_in_prepare <name> <minisign message>: makepkg must fail in prepare() with that message and leave no package.
expect_stop_in_prepare() {
    local dir=/tmp/work/$1 log=/tmp/work/$1.log status=0
    (cd "$dir" && runuser -u builder -- makepkg --nodeps --noconfirm) > "$log" 2>&1 || status=$?
    if ((status == 0)) || ! grep -Fq 'A failure occurred in prepare()' "$log" || ! grep -Fq -- "$2" "$log" ||
        compgen -G "$dir/*.pkg.tar.zst" > /dev/null; then
        cat "$log" >&2
        printf 'control %s: makepkg exit %s, expected a stop in prepare() with "%s" and no package\n' "$1" "$status" "$2" >&2
        return 1
    fi
    grep -F -e "$2" -e 'A failure occurred in prepare()' "$log"
}

bootstrap_omarchy_keyring() {
    local server=$1
    # Only the HTTPS keyring bootstrap uses this config, so it cannot relax Arch's normal signature policy.
    printf '[options]\nArchitecture = auto\n\n[omarchy]\nSigLevel = Never\nServer = %s\n' "$server" > /tmp/omarchy-keyring.conf &&
        pacman-key --init &&
        pacman --config /tmp/omarchy-keyring.conf -Sy --needed --noconfirm --noscriptlet omarchy/omarchy-keyring &&
        pacman-key --populate archlinux omarchy
}

# check_steps <channel> <version> <pkgrel> <package file>: install and inspect in a fresh container, the scratch folder read-only.
check_steps() {
    set -euo pipefail
    local channel=$1 version=$2 pkgrel=$3 package=/scratch/out/$4 output live_version comparison siglevel
    local server="https://pkgs.omarchy.org/$channel/x86_64"
    step="Point pacman at $channel"
    trap 'status=$?; ((status == 0)) || printf "FAIL %s (exit %s)\n" "$step" "$status" >&2' EXIT
    if ! bootstrap_omarchy_keyring "$server" > /tmp/keyring.log 2>&1; then
        cat /tmp/keyring.log >&2
        printf 'keyring: Omarchy keyring bootstrap failed on %s\n' "$channel" >&2
        return 1
    fi
    bash /opr-helpers/fast-ring-check.sh prepare "$channel" x86_64
    # Sample output: PackageRequired, PackageTrustedOnly, DatabaseOptional, DatabaseTrustedOnly, one per line.
    siglevel=$(pacman-conf --repo=omarchy SigLevel | tr '\n' ' ')
    if [[ " $siglevel " != *" PackageRequired "* || " $siglevel " != *" PackageTrustedOnly "* ]]; then
        printf 'pacman-conf: omarchy SigLevel on %s lacks PackageRequired or PackageTrustedOnly: %s\n' "$channel" "$siglevel" >&2
        return 1
    fi
    printf 'PASS %s: Omarchy SigLevel = %s\n' "$step" "${siglevel% }"

    step="Compare the candidate with live omarchy/pods on $channel"
    if ! output=$(pacman -Si omarchy/pods); then
        printf 'pacman: could not query live omarchy/pods on %s\n' "$channel" >&2
        return 1
    fi
    # Sample line: Version         : 1.0.0-1
    live_version=$(sed -n 's/^Version[[:space:]]*:[[:space:]]*//p' <<< "$output")
    if [[ -z $live_version || $live_version == *[[:space:]]* ]]; then
        printf 'pacman: expected one live omarchy/pods version on %s, got %q\n' "$channel" "$live_version" >&2
        return 1
    fi
    comparison=$(vercmp "$version-$pkgrel" "$live_version")
    case $comparison in
        0|1) ;;
        -1)
            printf 'vercmp: candidate %s is older than live omarchy/pods %s on %s\n' "$version-$pkgrel" "$live_version" "$channel" >&2
            return 1
            ;;
        *)
            printf 'vercmp: unexpected result %q comparing %s with %s on %s\n' "$comparison" "$version-$pkgrel" "$live_version" "$channel" >&2
            return 1
            ;;
    esac
    printf 'PASS %s: vercmp %s %s = %s\n' "$step" "$version-$pkgrel" "$live_version" "$comparison"

    step="Install live omarchy/pods on $channel"
    # pods ships no install scriptlet, and fast-ring-check.sh check installs with --noscriptlet too.
    pacman -S --noconfirm --noscriptlet omarchy/pods
    output=$(pacman -Q pods)
    [[ $output == "pods $live_version" ]] || { printf 'pacman: expected live pods %s on %s, installed %s\n' "$live_version" "$channel" "$output" >&2; return 1; }
    printf 'PASS %s: %s\n' "$step" "$output"

    step="Install the inspector's binutils on $channel"
    # The inspector runs readelf on every installed file, and the base image does not carry it.
    if ! pacman -S --needed --noconfirm binutils > /tmp/binutils.log 2>&1; then
        tail -n 20 /tmp/binutils.log >&2
        return 1
    fi
    command -v readelf > /dev/null
    printf 'PASS %s\n' "$step"

    step="Install and inspect on $channel"
    bash /opr-helpers/fast-ring-check.sh check /tmp/inspector-results "$package"
    if [[ ! -f /tmp/inspector-results || -s /tmp/inspector-results ]]; then
        cat /tmp/inspector-results >&2 || true
        printf 'inspector: problems on %s, or no result file\n' "$channel" >&2
        return 1
    fi
    output=$(pacman -Q pods)
    [[ $output == "pods $version-$pkgrel" ]] || { printf 'pacman: installed %s\n' "$output" >&2; return 1; }
    printf 'PASS %s: upgraded %s -> %s on %s; inspector result empty; %s\n' \
        "$step" "$live_version" "$version-$pkgrel" "$channel" "$(pacman -Q glibc libpipewire pipewire-pulse bluez | tr '\n' ' ')"

    step="ldd -r /usr/bin/pods on $channel"
    if ! ldd -r /usr/bin/pods > /tmp/ldd.log 2>&1; then
        cat /tmp/ldd.log >&2
        return 1
    fi
    # Sample line, after a tab: libpipewire-0.3.so.0 => /usr/lib/libpipewire-0.3.so.0 (0x00007f1753304000)
    if grep -e 'not found' -e 'undefined symbol' /tmp/ldd.log >&2; then return 1; fi
    grep -Fq 'libpipewire-0.3.so.0 => /usr/lib/' /tmp/ldd.log || { cat /tmp/ldd.log >&2; return 1; }
    printf 'PASS %s: %s libraries resolved\n' "$step" "$(grep -c ' => /' /tmp/ldd.log)"

    step="pods --version on $channel"
    output=$(pods --version)
    [[ $output == "pods $version" ]] || { printf 'pods --version printed %q\n' "$output" >&2; return 1; }
    printf 'PASS %s: %s\n' "$step" "$output"

    step="pods-ctl is a link to pods on $channel"
    [[ -L /usr/bin/pods-ctl && $(readlink /usr/bin/pods-ctl) == pods ]]
    printf 'PASS %s\n' "$step"

    step="The install hook helper does nothing in a container on $channel"
    output=$(/usr/lib/pods/package-user-setup 2>&1)
    [[ -z $output ]] || { printf 'package-user-setup printed: %s\n' "$output" >&2; return 1; }
    printf 'PASS %s\n' "$step"
    step=''
}

# run_container <ro|rw> <function> <argument>...: one fresh container with no host mounts, proxy or new privileges.
run_container() {
    local mode=$1 entry=$2 script
    shift 2
    script="$(declare -f build_steps stage_recipe generate_checksums expect_stop_in_prepare bootstrap_omarchy_keyring check_steps)"$'\n'"$entry"' "$@"'
    podman --default-mounts-file=/dev/null run --rm --http-proxy=false --security-opt=no-new-privileges --user 0 \
        --volume "$scratch:/scratch:$mode" --volume "$helpers:/opr-helpers:ro" \
        --entrypoint /usr/bin/env "$image" -i PATH=/usr/bin:/bin HOME=/root LC_ALL=C \
        /bin/bash -c "$script" bash "$@" < /dev/null
}

if (($# != 2)); then
    usage
    exit 2
fi
bundle=$(realpath -e -- "$1") || { printf 'bundle: no such file: %s\n' "$1" >&2; exit 2; }
[[ -f $bundle && -r $bundle ]] || { printf 'bundle: not a readable file: %s\n' "$bundle" >&2; exit 2; }
helpers=$(realpath -e -- "$2/helpers") || { printf 'Omarchy package repository: no helpers folder in %s\n' "$2" >&2; exit 2; }
[[ -f $helpers/fast-ring-check.sh ]] || { printf 'Omarchy package repository: no fast-ring-check.sh in %s\n' "$helpers" >&2; exit 2; }
# A colon would split the podman volume argument at the wrong place.
if [[ $helpers == *:* ]]; then
    printf 'refusing a colon in the Omarchy package repository path: %s\n' "$helpers" >&2
    exit 2
fi
command -v podman > /dev/null || { printf 'podman: not found on PATH\n' >&2; exit 2; }
# Sample line: pkgrel=1 in packaging/omarchy/pods/PKGBUILD.
mapfile -t pkgrel_lines < <(grep -E '^pkgrel=' "$recipe/PKGBUILD" || true)
if ((${#pkgrel_lines[@]} != 1)) || [[ ! ${pkgrel_lines[0]} =~ ^pkgrel=[0-9]+$ ]]; then
    printf 'recipe: expected one numeric pkgrel in %s\n' "$recipe/PKGBUILD" >&2
    exit 1
fi
pkgrel=${pkgrel_lines[0]#pkgrel=}
printf 'PASS %s: %s, %s\n' "$step" "$bundle" "$helpers"

step='Check upstream recipe drift'
check_recipe_drift "$2"

step='Make the scratch folder'
scratch_parent=$(realpath -e -- "${TMPDIR:-/tmp}")
# A colon would split the podman volume argument at the wrong place.
if [[ $scratch_parent == *:* ]]; then
    printf 'refusing to run with a colon in the temporary folder: %s\n' "$scratch_parent" >&2
    exit 1
fi
scratch=$(mktemp -d "$scratch_parent/pods-omarchy-recipe-check.XXXXXX")
touch "$scratch/$marker"
[[ $scratch == /?* && -f $scratch/$marker ]]
cp -- "$bundle" "$scratch/bundle.tar.zst"
mkdir "$scratch/recipe"
cp -- "$recipe/PKGBUILD" "$recipe/90-pods-user-setup.hook" "$recipe/package-user-setup" "$scratch/recipe/"
printf 'PASS %s: %s\n' "$step" "$scratch"

step='Negative controls, then the build'
run_container rw build_steps "$arch" "$pkgrel"

step='Read the build result'
version=$(< "$scratch/out/version")
# The build container wrote this file, so it is checked before use.
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { printf 'build: unusable version %q\n' "$version" >&2; exit 1; }
package="pods-$version-$pkgrel-$arch.pkg.tar.zst"
packages=("$scratch"/out/*.pkg.tar.zst)
[[ ${#packages[@]} == 1 && ${packages[0]} == "$scratch/out/$package" ]] || {
    printf 'build: expected only %s in %s\n' "$package" "$scratch/out" >&2
    exit 1
}
printf 'PASS %s: %s\n' "$step" "$package"

for channel in "${channels[@]}"; do
    step="Check on $channel"
    run_container ro check_steps "$channel" "$version" "$pkgrel" "$package"
done
step=''
printf 'PASS the recipe builds, refuses a bad signature and upgrades in place on %s\n' "${channels[*]}"
