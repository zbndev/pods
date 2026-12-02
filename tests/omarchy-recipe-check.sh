#!/usr/bin/env bash
# Runs packaging/ci/omarchy-recipe-check.sh with a stub podman against a copied recipe inside its own fixture.
set -euo pipefail
shopt -s inherit_errexit
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
fixture_parent=$(realpath -e -- "${TMPDIR:-/tmp}")
# A colon splits every PATH entry built from the fixture, and omarchy-recipe-check.sh refuses one in TMPDIR.
if [[ $fixture_parent == *:* ]]; then
    printf 'refusing to run with a colon in the temporary folder: %s\n' "$fixture_parent" >&2
    exit 1
fi
fixture=$(mktemp -d "$fixture_parent/pods-omarchy-recipe-check-test.XXXXXX")
marker=.pods-omarchy-recipe-check-test-fixture
touch "$fixture/$marker"
cleanup() {
    if [[ $fixture == /?* && $fixture == "$fixture_parent"/pods-omarchy-recipe-check-test.* && -f $fixture/$marker ]]; then
        rm -rf -- "$fixture"
    fi
}
trap cleanup EXIT
[[ $fixture == /?* && -f $fixture/$marker ]]

fail() {
    printf 'omarchy-recipe-check test: %s\n' "$*" >&2
    if [[ -s step.log ]]; then cat -- step.log >&2; fi
    if [[ -s $TEST_PODMAN_CALLS ]]; then cat -- "$TEST_PODMAN_CALLS" >&2; fi
    exit 1
}

cd -- "$fixture"
mkdir -p -- stubs tmp opr/helpers 'opr:colon/helpers' repo/packaging/ci repo/packaging/omarchy
cp -- "$root/packaging/ci/omarchy-recipe-check.sh" repo/packaging/ci/
cp -R -- "$root/packaging/omarchy/pods" repo/packaging/omarchy/
chmod u+w -- repo/packaging/omarchy/pods/PKGBUILD
: > bundle.tar.zst
: > opr/helpers/fast-ring-check.sh
: > 'opr:colon/helpers/fast-ring-check.sh'
: > step.log

copy_script=$fixture/repo/packaging/ci/omarchy-recipe-check.sh
copy_pkgbuild=$fixture/repo/packaging/omarchy/pods/PKGBUILD
export TEST_PODMAN_CALLS=$fixture/podman-calls.log
export TEST_VERSION=1.0.0
: > "$TEST_PODMAN_CALLS"

# The stub records each container call and fakes the build output; the pkgrel uses inside build_steps and check_steps never run here.
cat > stubs/podman <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
scratch=''
entry=''
while (($# > 0)); do
    case $1 in
        --volume)
            # Sample value: /tmp/.../pods-omarchy-recipe-check.XXXXXX:/scratch:rw.
            if [[ ${2:-} == *:/scratch:* ]]; then
                scratch=${2%:/scratch:*}
            fi
            shift 2
            ;;
        -c)
            # Sample last line: build_steps "$@" or check_steps "$@".
            entry=${2##*$'\n'}
            entry=${entry%% *}
            shift 2
            break
            ;;
        *) shift ;;
    esac
done
if [[ ${1:-} == bash ]]; then shift; fi
printf '%s\n' "$entry $*" >> "$TEST_PODMAN_CALLS"
if [[ $entry == build_steps ]]; then
    [[ -n $scratch ]] || exit 1
    # Sample line: pkgrel=2 in the staged PKGBUILD.
    pkgrel=$(grep -m1 -E '^pkgrel=' "$scratch/recipe/PKGBUILD")
    pkgrel=${pkgrel#pkgrel=}
    mkdir -p -- "$scratch/out"
    printf '%s\n' "$TEST_VERSION" > "$scratch/out/version"
    : > "$scratch/out/pods-$TEST_VERSION-$pkgrel-x86_64.pkg.tar.zst"
fi
STUB
chmod 0755 -- stubs/podman

# Writes a copy of PKGBUILD with its pkgrel line replaced by the given text.
write_pkgbuild() {
    local replacement=$1 line
    # Sample line: pkgrel=1 in packaging/omarchy/pods/PKGBUILD.
    while IFS= read -r line || [[ -n $line ]]; do
        if [[ $line == pkgrel=* ]]; then
            printf '%s\n' "$replacement"
        else
            printf '%s\n' "$line"
        fi
    done < "$root/packaging/omarchy/pods/PKGBUILD" > "$copy_pkgbuild"
}

# Runs the copied recipe check against one Omarchy package checkout; leaves its exit code in $status and output in step.log.
run_check() {
    local opr_dir=$1
    : > "$TEST_PODMAN_CALLS"
    status=0
    TMPDIR="$fixture/tmp" PATH="$fixture/stubs:$PATH" \
        bash "$copy_script" "$fixture/bundle.tar.zst" "$opr_dir" > step.log 2>&1 || status=$?
}

# Asserts exit 0 and that build_steps plus all three channel checks received the given pkgrel.
expect_pkgrel_run() {
    local pkgrel=$1 expected pkg="pods-$TEST_VERSION-$1-x86_64.pkg.tar.zst"
    ((status == 0)) || fail "expected exit 0 for pkgrel=$pkgrel, got $status"
    expected=$(printf '%s\n' \
        "build_steps x86_64 $pkgrel" \
        "check_steps stable $TEST_VERSION $pkgrel $pkg" \
        "check_steps rc $TEST_VERSION $pkgrel $pkg" \
        "check_steps edge $TEST_VERSION $pkgrel $pkg")
    [[ $(< "$TEST_PODMAN_CALLS") == "$expected" ]] || fail "unexpected podman calls for pkgrel=$pkgrel"
}

# Sample line: pkgrel=1 in packaging/omarchy/pods/PKGBUILD.
mapfile -t repo_pkgrel_lines < <(grep -E '^pkgrel=' "$root/packaging/omarchy/pods/PKGBUILD" || true)
if ((${#repo_pkgrel_lines[@]} != 1)) || [[ ! ${repo_pkgrel_lines[0]} =~ ^pkgrel=[0-9]+$ ]]; then
    fail "could not read a single numeric pkgrel from $root/packaging/omarchy/pods/PKGBUILD"
fi
repo_pkgrel=${repo_pkgrel_lines[0]#pkgrel=}

printf '%s\n' 'Testing pkgrel=2 in the copied recipe'
write_pkgbuild 'pkgrel=2'
run_check "$fixture/opr"
expect_pkgrel_run 2

printf '%s\n' "Testing the repository pkgrel ($repo_pkgrel)"
cat -- "$root/packaging/omarchy/pods/PKGBUILD" > "$copy_pkgbuild"
run_check "$fixture/opr"
expect_pkgrel_run "$repo_pkgrel"

printf '%s\n' 'Testing a helpers path with a colon'
run_check "$fixture/opr:colon"
((status == 2)) || fail "expected exit 2 for a colon in the helpers path, got $status"
grep -Fq -- "refusing a colon in the Omarchy package repository path: $fixture/opr:colon/helpers" step.log ||
    fail 'missing colon refusal message'
[[ ! -s $TEST_PODMAN_CALLS ]] || fail 'podman was called despite a colon in the helpers path'

printf '%s\n' 'Testing a non-numeric pkgrel in the copied recipe'
write_pkgbuild 'pkgrel=abc'
run_check "$fixture/opr"
((status == 1)) || fail "expected exit 1 for a non-numeric pkgrel, got $status"
grep -Fq -- "recipe: expected one numeric pkgrel in $copy_pkgbuild" step.log ||
    fail 'missing bad-pkgrel message for non-numeric value'
[[ ! -s $TEST_PODMAN_CALLS ]] || fail 'podman was called for a non-numeric pkgrel'

printf '%s\n' 'Testing two pkgrel lines in the copied recipe'
write_pkgbuild $'pkgrel=1\npkgrel=2'
run_check "$fixture/opr"
((status == 1)) || fail "expected exit 1 for duplicate pkgrel lines, got $status"
grep -Fq -- "recipe: expected one numeric pkgrel in $copy_pkgbuild" step.log ||
    fail 'missing bad-pkgrel message for duplicate lines'
[[ ! -s $TEST_PODMAN_CALLS ]] || fail 'podman was called for duplicate pkgrel lines'

printf '%s\n' 'Testing an upstream checkout with no pods recipe folder'
cat -- "$root/packaging/omarchy/pods/PKGBUILD" > "$copy_pkgbuild"
mkdir -p -- opr/pkgbuilds/other
run_check "$fixture/opr"
((status == 1)) || fail "expected exit 1 for a checkout with no pods recipe, got $status"
grep -Fq 'recipe drift: no pods recipe folder' step.log || fail 'missing no-recipe drift message'
[[ ! -s $TEST_PODMAN_CALLS ]] || fail 'podman was called despite a missing upstream recipe'

printf '%s\n' 'Testing matching upstream wiring with a different version, pkgrel and generated checksums'
cp -R -- repo/packaging/omarchy/pods opr/pkgbuilds/
sed -i -e 's/^pkgver=.*/pkgver=2.0.0/' -e 's/^pkgrel=.*/pkgrel=3/' -e '/^# sha256sums,/d' opr/pkgbuilds/pods/PKGBUILD
cat >> opr/pkgbuilds/pods/PKGBUILD <<'PKGBUILD'
sha256sums=('a'
            'b')
sha256sums_x86_64=('c')
PKGBUILD
run_check "$fixture/opr"
expect_pkgrel_run "$repo_pkgrel"

printf '%s\n' 'Testing upstream PKGBUILD dependency drift'
sed -i "s/^depends=(/depends=('extra-dependency' /" opr/pkgbuilds/pods/PKGBUILD
run_check "$fixture/opr"
((status == 1)) || fail "expected exit 1 for upstream PKGBUILD drift, got $status"
grep -Fq 'recipe drift: PKGBUILD' step.log || fail 'missing PKGBUILD drift message'
[[ ! -s $TEST_PODMAN_CALLS ]] || fail 'podman was called despite PKGBUILD drift'

printf '%s\n' 'Testing upstream helper drift'
printf '# changed upstream\n' >> opr/pkgbuilds/pods/package-user-setup
run_check "$fixture/opr"
((status == 1)) || fail "expected exit 1 for upstream helper drift, got $status"
grep -Fq 'recipe drift: package-user-setup' step.log || fail 'missing helper drift message'
[[ ! -s $TEST_PODMAN_CALLS ]] || fail 'podman was called despite helper drift'

printf '%s\n' 'Omarchy recipe check tests passed'
