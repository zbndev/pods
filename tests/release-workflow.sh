#!/usr/bin/env bash
# Pins release.yml publish guards and runs its main-ancestry step in a scratch repository of its own.
set -euo pipefail
shopt -s inherit_errexit
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
# shellcheck source=tests/strict-apt-updates.sh
source "$root/tests/strict-apt-updates.sh"
workflow=$root/.github/workflows/release.yml
fixture_parent=$(realpath -e -- "${TMPDIR:-/tmp}")
fixture=$(mktemp -d "$fixture_parent/pods-release-workflow.XXXXXX")
marker=.pods-release-workflow-fixture
touch "$fixture/$marker"
cleanup() {
    if [[ $fixture == "$fixture_parent"/pods-release-workflow.* && -f $fixture/$marker ]]; then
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
job_line='  publish:'
job_indent='  '
expected_publish_if="    if: github.event_name == 'push' && github.ref_type == 'tag'"
checkout_prefix='      - uses: actions/checkout@'
full_history_line='          fetch-depth: 0'
step_line='      - id: main-ancestry'
step_prefix='      - '
step_indent='        '
run_line='        run: |'
script_indent='          '
expected_apt_installs=3
apt_helper=$root/packaging/ci/apt-install.sh

fail() {
    printf 'release-workflow test: %s\n' "$*" >&2
    exit 1
}

# Sample lines are '  publish:', '    if: ...', '      - uses: actions/checkout@...', '      - id: main-ancestry', and 'PODS_MINISIGN_KEY'.
check_publish_structure() {
    local line line_no=0 in_publish=false in_checkout=false in_ancestry=false
    local publish_if_found=false checkout_line=0 checkout_full_history=false ancestry_line=0 key_line=0
    local forbidden_ancestry_key="^${step_indent}(continue-on-error|if)[[:blank:]]*:"
    while IFS= read -r line || [[ -n $line ]]; do
        line_no=$((line_no + 1))
        if [[ $line == "$job_line" ]]; then
            in_publish=true
            continue
        fi
        if [[ $in_publish == true && $line == "$job_indent"[![:space:]]* ]]; then
            in_publish=false
            in_checkout=false
            in_ancestry=false
        fi
        [[ $in_publish == true ]] || continue
        if [[ $line == "$expected_publish_if" ]]; then
            publish_if_found=true
        fi
        if [[ $line == "$step_prefix"* ]]; then
            in_checkout=false
            in_ancestry=false
            if [[ $line == "$checkout_prefix"* && $checkout_line -eq 0 ]]; then
                checkout_line=$line_no
                in_checkout=true
            elif [[ $line == "$step_line" && $ancestry_line -eq 0 ]]; then
                ancestry_line=$line_no
                in_ancestry=true
            fi
        elif [[ $in_checkout == true && $line == "$full_history_line" ]]; then
            checkout_full_history=true
        elif [[ $in_ancestry == true && $line =~ $forbidden_ancestry_key ]]; then
            fail "main-ancestry step (line $line_no) must not set ${BASH_REMATCH[1]}: $line"
        fi
        if [[ $line == *PODS_MINISIGN_KEY* && $key_line -eq 0 ]]; then
            key_line=$line_no
        fi
    done < "$workflow"
    [[ $publish_if_found == true ]] || fail "publish job lacks exact condition: $expected_publish_if"
    [[ $checkout_line -gt 0 && $checkout_full_history == true ]] || fail 'publish checkout does not set fetch-depth: 0'
    [[ $ancestry_line -gt 0 ]] || fail "publish job lacks ancestry step: $step_line"
    [[ $key_line -gt 0 ]] || fail 'publish job has no PODS_MINISIGN_KEY step to order against'
    (( checkout_line < ancestry_line )) || fail "ancestry step (line $ancestry_line) does not follow checkout (line $checkout_line)"
    (( ancestry_line < key_line )) || fail "ancestry step (line $ancestry_line) is not before PODS_MINISIGN_KEY (line $key_line)"
}

# Sample lines are '  publish:', '      - id: main-ancestry', '        run: |', and '          if ...'.
ancestry_script() {
    local line in_job=false in_step=false in_script=false
    while IFS= read -r line || [[ -n $line ]]; do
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

# Runs the extracted ancestry script in the given checkout directory; sets $status and writes step.log.
run_ancestry() {
    local repo_dir=$1 sha=$2 tag=$3
    status=0
    (cd -- "$repo_dir" && GITHUB_SHA=$sha TAG=$tag \
        bash --noprofile --norc -euo pipefail "$fixture/ancestry.sh") > step.log 2>&1 || status=$?
}

cd -- "$fixture"

printf '%s\n' 'Testing release.yml publish guards and step ordering'
check_publish_structure

printf '%s\n' 'Testing apt-install helper calls in release.yml'
check_workflow_apt_helper "$workflow" "$expected_apt_installs"
check_strict_apt_updates "$apt_helper" 1

ancestry_script > ancestry.sh || fail "could not read the main-ancestry step from $workflow"
grep -Fq 'git merge-base --is-ancestor' ancestry.sh || fail "main-ancestry step does not run git merge-base --is-ancestor"

git init --bare --quiet --initial-branch=main remote.git
git init --quiet --initial-branch=main seed
printf 'base\n' > seed/README.md
git -C seed add README.md
git -C seed -c user.name=test -c user.email=test@example.invalid commit --quiet -m base
main_base_sha=$(git -C seed rev-parse HEAD)
git -C seed tag v1.0.0 "$main_base_sha"
printf 'tip\n' >> seed/README.md
git -C seed add README.md
git -C seed -c user.name=test -c user.email=test@example.invalid commit --quiet -m tip
main_tip_sha=$(git -C seed rev-parse HEAD)
git -C seed remote add origin "$fixture/remote.git"
git -C seed push --quiet origin main refs/tags/v1.0.0

git -C seed checkout --quiet -b side "$main_base_sha"
printf 'side\n' > seed/side.txt
git -C seed add side.txt
git -C seed -c user.name=test -c user.email=test@example.invalid commit --quiet -m side
off_main_sha=$(git -C seed rev-parse HEAD)
git -C seed tag v1.0.1-side "$off_main_sha"
git -C seed push --quiet origin side refs/tags/v1.0.1-side

# Mirrors actions/checkout with fetch-depth: 0 (all branches under origin/* and all tags).
git init --quiet checkout
git -C checkout remote add origin "$fixture/remote.git"
git -C checkout fetch --quiet --no-tags --prune --no-recurse-submodules origin \
    '+refs/heads/*:refs/remotes/origin/*' '+refs/tags/*:refs/tags/*'

printf '%s\n' 'Testing a tagged commit at the tip of main'
git -C checkout checkout --quiet --detach "$main_tip_sha"
run_ancestry "$fixture/checkout" "$main_tip_sha" v1.0.1
[[ $status -eq 0 ]] || { cat step.log >&2; fail "expected exit 0 for tip of main, got $status"; }

printf '%s\n' 'Testing an earlier tagged commit on main'
git -C checkout checkout --quiet --detach refs/tags/v1.0.0
run_ancestry "$fixture/checkout" "$main_base_sha" v1.0.0
[[ $status -eq 0 ]] || { cat step.log >&2; fail "expected exit 0 for ancestor of main, got $status"; }

printf '%s\n' 'Testing a tagged commit off main'
git -C checkout checkout --quiet --detach refs/tags/v1.0.1-side
run_ancestry "$fixture/checkout" "$off_main_sha" v1.0.1-side
[[ $status -ne 0 ]] || { cat step.log >&2; fail 'expected non-zero exit for a commit off main'; }
grep -Fq -- "$off_main_sha" step.log || { cat step.log >&2; fail 'refusal message did not name the commit'; }
grep -Fq -- 'is not an ancestor of origin/main' step.log || { cat step.log >&2; fail 'refusal message did not say the commit is off origin/main'; }

printf '%s\n' 'Testing a shallow tag-only checkout without origin/main'
git init --quiet shallow
git -C shallow remote add origin "$fixture/remote.git"
git -C shallow fetch --quiet --no-tags --depth=1 origin '+refs/tags/v1.0.0:refs/tags/v1.0.0'
git -C shallow checkout --quiet --detach refs/tags/v1.0.0
run_ancestry "$fixture/shallow" "$main_base_sha" v1.0.0
[[ $status -ne 0 ]] || { cat step.log >&2; fail 'expected non-zero exit when origin/main is absent'; }
grep -Fq -- 'could not compare it with origin/main' step.log || { cat step.log >&2; fail 'missing origin/main message did not say the comparison failed'; }

printf '%s\n' 'Release workflow tests passed'
