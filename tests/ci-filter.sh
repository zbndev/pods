#!/usr/bin/env bash
# Runs the path filter step of ci.yml, as the runner does, against a throwaway repository of its own.
set -euo pipefail
shopt -s inherit_errexit
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
# shellcheck source=tests/strict-apt-updates.sh
source "$root/tests/strict-apt-updates.sh"
workflow=$root/.github/workflows/ci.yml
fixture_parent=$(realpath -e -- "${TMPDIR:-/tmp}")
fixture=$(mktemp -d "$fixture_parent/pods-ci-filter.XXXXXX")
marker=.pods-ci-filter-fixture
touch "$fixture/$marker"
cleanup() {
    if [[ $fixture == "$fixture_parent"/pods-ci-filter.* && -f $fixture/$marker ]]; then
        rm -rf -- "$fixture"
    fi
}
trap cleanup EXIT
[[ $fixture == /?* && -f $fixture/$marker ]]
# A caller's GIT_DIR or GIT_INDEX_FILE, as a git hook sets them, would point the fixture's git commands at the caller's repository.
for git_var in "${!GIT_@}"; do
    unset "$git_var"
done
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
job_line='  changes:'
job_indent='  '
step_line='      - id: filter'
step_indent='        '
run_line='        run: |'
script_indent='          '
missing_commit=0000000000000000000000000000000000000001
output_names=(rust pw_ffi pw_sanitize plugin packaging licenses slow home_manager user_unit)
expected_apt_installs=6
apt_helper=$root/packaging/ci/apt-install.sh

fail() {
    printf 'ci-filter test: %s\n' "$*" >&2
    exit 1
}

# Sample lines are '  changes:', '      - id: filter', '        run: |', and '          if [ "$EVENT_NAME" != pull_request ]; then'.
filter_script() {
    local line in_job=false in_step=false in_script=false
    while IFS= read -r line; do
        if [[ $in_script == true ]]; then
            if [[ $line == "$script_indent"* ]]; then
                printf '%s\n' "${line#"$script_indent"}"
            elif [[ -z $line ]]; then
                printf '\n'
            else
                return 0
            fi
        elif [[ $line == "$job_line" ]]; then
            in_job=true
        elif [[ $in_job == true && $line == "$job_indent"[![:space:]]* ]]; then
            return 1
        elif [[ $in_job == true && $line == "$step_line" ]]; then
            in_step=true
        elif [[ $in_step == true && $line == "$run_line" ]]; then
            in_script=true
        elif [[ $in_step == true && -n $line && $line != "$step_indent"* ]]; then
            return 1
        fi
    done < "$workflow"
    [[ $in_script == true ]]
}

# Commits one changed path on a branch of its own off the base commit, and prints the new commit.
commit_change() {
    local branch=$1 path=$2
    git -C repo checkout --quiet -b "$branch" "$base"
    mkdir -p -- "repo/$(dirname -- "$path")"
    printf '%s\n' "$branch" > "repo/$path"
    git -C repo add -- "$path"
    git -C repo -c user.name=test -c user.email=test@example.invalid commit --quiet -m "$branch"
    git -C repo rev-parse HEAD
}

# Runs the step for one event, base and head; leaves its outputs in outputs.txt and its status in $status.
run_filter() {
    local event=$1 base_sha=$2 head_sha=$3
    : > outputs.txt
    status=0
    (cd repo && EVENT_NAME=$event BASE_SHA=$base_sha HEAD_SHA=$head_sha HAS_SLOW_LABEL=false \
        GITHUB_OUTPUT=$fixture/outputs.txt bash --noprofile --norc -e "$fixture/filter.sh") > step.log 2>&1 || status=$?
}

expect_output() {
    local line=$1
    grep -Fxq -- "$line" outputs.txt || {
        cat step.log outputs.txt >&2
        fail "expected the output $line"
    }
}

cd -- "$fixture"
printf '%s\n' 'Testing apt-install helper calls in ci.yml'
check_workflow_apt_helper "$workflow" "$expected_apt_installs"
check_strict_apt_updates "$apt_helper" 1
filter_script > filter.sh || fail "could not read the filter step from $workflow"
grep -Fq 'git -c core.quotepath=false diff' filter.sh || fail "could not read the filter step from $workflow"
! grep -Eq '(^|\|)tests/\*\.js(\||\))' filter.sh || fail 'filter must not keep the shadowed tests/*.js pattern'
git init --quiet --initial-branch=main repo
printf 'base\n' > repo/README.md
git -C repo add README.md
git -C repo -c user.name=test -c user.email=test@example.invalid commit --quiet -m base
base=$(git -C repo rev-parse HEAD)

printf '%s\n' 'Testing a base commit that git cannot read'
head=$(commit_change unreadable-base docs/notes.md)
run_filter pull_request "$missing_commit" "$head"
[[ $status -ne 0 ]] || { cat outputs.txt >&2; fail 'the step passed although git diff failed'; }
[[ ! -s outputs.txt ]] || { cat outputs.txt >&2; fail 'the step wrote outputs although git diff failed'; }

printf '%s\n' 'Testing a change to the shared test support'
for path in crates/daemon/tests/support/mod.rs crates/daemon/tests/support/audio/server.rs; do
    head=$(commit_change "support-${path##*/}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output slow=true
done

printf '%s\n' 'Testing ignored-test files and ci.yml that start the slow job'
for path in .github/workflows/ci.yml crates/daemon/tests/adapter.rs crates/daemon/tests/adverts/wear.rs \
    crates/daemon/tests/adverts/pairs.rs crates/xtask/tests/capture/analysed.rs \
    crates/xtask/tests/opus_baseline.rs; do
    head=$(commit_change "slow-${path//[\/.]/-}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output slow=true
done

printf '%s\n' 'Testing paths read by the plugin checks'
for path in packaging/icons/pods-pro-symbolic.svg crates/daemon/src/daemon/tray/item.rs \
    crates/daemon/src/daemon/tray/menu.rs crates/core/tests/fixtures/status-disconnected.json \
    tests/model.test.js; do
    head=$(commit_change "plugin-${path//[\/.]/-}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output plugin=true
done

printf '%s\n' 'Testing a non-ASCII path that core.quotepath would wrap in quotes'
head=$(commit_change non-ascii-icon $'packaging/icons/caf\xc3\xa9.svg')
run_filter pull_request "$base" "$head"
[[ $status -eq 0 ]] || { cat step.log >&2; fail 'the step failed for a non-ASCII path'; }
expect_output plugin=true
expect_output packaging=true

printf '%s\n' 'Testing changes that do not start the slow job'
head=$(commit_change daemon-source crates/daemon/src/lib.rs)
run_filter pull_request "$base" "$head"
[[ $status -eq 0 ]] || { cat step.log >&2; fail 'the step failed for a daemon source change'; }
expect_output rust=true
expect_output slow=false
head=$(commit_change documents docs/notes.md)
run_filter pull_request "$base" "$head"
[[ $status -eq 0 ]] || { cat step.log >&2; fail 'the step failed for a document change'; }
for name in "${output_names[@]}"; do
    expect_output "$name=false"
done

printf '%s\n' 'Testing a change to the distro workflow or its script test'
for path in .github/workflows/distros.yml tests/distros-script.sh; do
    head=$(commit_change "distro-${path##*/}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output packaging=true
    expect_output rust=false
done

printf '%s\n' 'Testing a change to the shared strict apt update helper'
head=$(commit_change strict-apt-updates tests/strict-apt-updates.sh)
run_filter pull_request "$base" "$head"
[[ $status -eq 0 ]] || { cat step.log >&2; fail 'the step failed for tests/strict-apt-updates.sh'; }
expect_output packaging=true
expect_output rust=false

printf '%s\n' 'Testing a change to a sourced packaging test part'
head=$(commit_change packaging-part tests/packaging/10-archive-and-licenses.sh)
run_filter pull_request "$base" "$head"
[[ $status -eq 0 ]] || { cat step.log >&2; fail 'the step failed for tests/packaging/10-archive-and-licenses.sh'; }
expect_output packaging=true
expect_output rust=false

printf '%s\n' 'Testing a change to the LICENSE shipped in packages'
head=$(commit_change license LICENSE)
run_filter pull_request "$base" "$head"
[[ $status -eq 0 ]] || { cat step.log >&2; fail 'the step failed for LICENSE'; }
expect_output rust=false
expect_output packaging=true

printf '%s\n' 'Testing a change to the Omarchy recipe or its check script'
for path in packaging/omarchy/pods/PKGBUILD packaging/omarchy/pods/.omarchy/package.json packaging/omarchy/pods/package-user-setup \
    packaging/omarchy/pods/test.sh packaging/ci/omarchy-recipe-check.sh; do
    head=$(commit_change "recipe-${path//\//-}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output packaging=true
    expect_output rust=false
done

printf '%s\n' 'Testing a change to the apt install helper or its test'
for path in packaging/ci/apt-install.sh tests/apt-install.sh; do
    head=$(commit_change "apt-install-${path//[\/.]/-}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output packaging=true
    expect_output rust=false
done

printf '%s\n' 'Testing a change to each path that starts the Home Manager job'
for path in flake.nix flake.lock packaging/nix/home-manager.nix packaging/nix/package.nix \
    packaging/icons/pods-pro-symbolic.svg packaging/gnome-extension/pods@superwhisper.com/extension.js \
    packaging/plasma-widget/com.superwhisper.pods/metadata.json packaging/systemd/podsd.service \
    packaging/third-party-licenses.txt Model.js LICENSE crates/daemon/src/main.rs crates/daemon/Cargo.toml \
    .cargo/config.toml rust-toolchain.toml Cargo.lock Cargo.toml tests/home-manager.nix tests/home-manager.sh \
    .github/workflows/ci.yml; do
    head=$(commit_change "home-manager-${path//[\/.]/-}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output home_manager=true
done

printf '%s\n' 'Testing changes that must not start the Home Manager job'
for path in packaging/omarchy/pods/PKGBUILD packaging/install.sh; do
    head=$(commit_change "no-home-manager-${path//[\/.]/-}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output home_manager=false
done

printf '%s\n' 'Testing a change to each path that starts the user-unit job'
for path in packaging/systemd/podsd.service packaging/package/podsd.service packaging/package/pods-setup.service \
    packaging/install.sh packaging/uninstall.sh packaging/common.sh packaging/dependencies.sh \
    packaging/ci/apt-install.sh packaging/ci/user-unit-start.sh tests/user-unit-start.sh .github/workflows/ci.yml \
    crates/daemon/src/main.rs Cargo.toml Cargo.lock rust-toolchain.toml .cargo/config.toml; do
    head=$(commit_change "user-unit-${path//[\/.]/-}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output user_unit=true
done

printf '%s\n' 'Testing changes that must not start the user-unit job'
for path in packaging/icons/pods-pro-symbolic.svg packaging/omarchy/pods/PKGBUILD tests/apt-install.sh; do
    head=$(commit_change "no-user-unit-${path//[\/.]/-}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output user_unit=false
done

printf '%s\n' 'Testing a change to the user-unit helper or its test starts packaging without rust'
for path in packaging/ci/user-unit-start.sh tests/user-unit-start.sh; do
    head=$(commit_change "user-unit-packaging-${path//[\/.]/-}" "$path")
    run_filter pull_request "$base" "$head"
    [[ $status -eq 0 ]] || { cat step.log >&2; fail "the step failed for $path"; }
    expect_output packaging=true
    expect_output user_unit=true
    expect_output rust=false
done

printf '%s\n' 'Testing a push, which runs every check'
run_filter push '' ''
[[ $status -eq 0 ]] || { cat step.log >&2; fail 'the step failed for a push'; }
for name in "${output_names[@]}"; do
    expect_output "$name=true"
done

printf '%s\n' 'Path filter tests passed'
