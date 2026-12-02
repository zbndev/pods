#!/usr/bin/env bash
# Runs packaging/ci/user-unit-start.sh with stub commands, client, systemctl, journalctl and unshare in its own fixture.
set -euo pipefail
shopt -s inherit_errexit
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
helper=$root/packaging/ci/user-unit-start.sh
fixture_parent=$(realpath -e -- "${TMPDIR:-/tmp}")
# A colon splits every PATH entry built from the fixture.
if [[ $fixture_parent == *:* ]]; then
    printf 'refusing to run with a colon in the temporary folder: %s\n' "$fixture_parent" >&2
    exit 1
fi
fixture=$(mktemp -d "$fixture_parent/pods-user-unit-start-test.XXXXXX")
marker=.pods-user-unit-start-test-fixture
touch "$fixture/$marker"
cleanup() {
    if [[ $fixture == /?* && $fixture == "$fixture_parent"/pods-user-unit-start-test.* && -f $fixture/$marker ]]; then
        rm -rf -- "$fixture"
    fi
}
trap cleanup EXIT
[[ $fixture == /?* && -f $fixture/$marker ]]

usage_exit=2
wrong_host_exit=1
command_fail_exit=42
daemon_unavailable_exit=69
not_found_exit=4
journal_lines=50
unit_name=podsd.service
pods_client=$fixture/home/.local/bin/pods
userns_file=$fixture/apparmor_restrict_unprivileged_userns
absent_userns_file=$fixture/no-such-userns-file
control_line='user-unit-start: control unshare --user --map-root-user true exited'
healthy_reply='{"connected":false,"schema_version":1}'

fail() {
    printf 'user-unit-start test: %s\n' "$*" >&2
    if [[ -s $fixture/step.out ]]; then cat -- "$fixture/step.out" >&2; fi
    if [[ -s $fixture/step.err ]]; then cat -- "$fixture/step.err" >&2; fi
    if [[ -s $fixture/commands.log ]]; then cat -- "$fixture/commands.log" >&2; fi
    if [[ -s $fixture/arguments.log ]]; then cat -- "$fixture/arguments.log" >&2; fi
    exit 1
}

cd -- "$fixture"
mkdir -p -- stubs home/.local/bin
: > step.out
: > step.err
: > commands.log
: > arguments.log

export TEST_COMMANDS=$fixture/commands.log
export TEST_ARGUMENTS=$fixture/arguments.log
# Each stub exits with this when the helper calls it with arguments it does not expect.
export TEST_UNEXPECTED_ARGUMENTS_EXIT=99

cat > stubs/systemctl <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'systemctl%s\n' "$(printf ' %s' "$@")" >> "$TEST_COMMANDS"
if [[ "$*" == '--user status podsd.service --no-pager' ]]; then
    if [[ -n ${STUB_STATUS_STDOUT:-} ]]; then
        printf '%s\n' "$STUB_STATUS_STDOUT"
    fi
    if [[ -n ${STUB_STATUS_STDERR:-} ]]; then
        printf '%s\n' "$STUB_STATUS_STDERR" >&2
    fi
    exit "${STUB_STATUS_EXIT:-0}"
else
    printf 'systemctl stub saw unexpected arguments: %s\n' "$*" >&2
    exit "$TEST_UNEXPECTED_ARGUMENTS_EXIT"
fi
STUB

cat > stubs/journalctl <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'journalctl%s\n' "$(printf ' %s' "$@")" >> "$TEST_COMMANDS"
if [[ "$*" != '--user -u podsd.service --no-pager -n 50' ]]; then
    printf 'journalctl stub saw unexpected arguments: %s\n' "$*" >&2
    exit "$TEST_UNEXPECTED_ARGUMENTS_EXIT"
fi
if [[ -n ${STUB_JOURNAL_STDOUT:-} ]]; then
    printf '%s\n' "$STUB_JOURNAL_STDOUT"
fi
if [[ -n ${STUB_JOURNAL_STDERR:-} ]]; then
    printf '%s\n' "$STUB_JOURNAL_STDERR" >&2
fi
exit "${STUB_JOURNAL_EXIT:-0}"
STUB

cat > stubs/unshare <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'unshare%s\n' "$(printf ' %s' "$@")" >> "$TEST_COMMANDS"
if [[ "$*" != '--user --map-root-user true' ]]; then
    printf 'unshare stub saw unexpected arguments: %s\n' "$*" >&2
    exit "$TEST_UNEXPECTED_ARGUMENTS_EXIT"
fi
exit "${STUB_UNSHARE_STATUS:-0}"
STUB

cat > "$pods_client" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'pods%s\n' "$(printf ' %s' "$@")" >> "$TEST_COMMANDS"
if [[ "$*" != 'status' ]]; then
    printf 'pods stub saw unexpected arguments: %s\n' "$*" >&2
    exit "$TEST_UNEXPECTED_ARGUMENTS_EXIT"
fi
if [[ -n ${STUB_PODS_STDOUT:-} ]]; then
    printf '%s\n' "$STUB_PODS_STDOUT"
fi
if [[ -n ${STUB_PODS_STDERR:-} ]]; then
    printf '%s\n' "$STUB_PODS_STDERR" >&2
fi
exit "${STUB_PODS_EXIT:-0}"
STUB

cat > stubs/fake-installer <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'fake-installer\n' >> "$TEST_COMMANDS"
printf '%s\n' "$@" > "$TEST_ARGUMENTS"
if [[ -n ${STUB_COMMAND_STDOUT:-} ]]; then
    printf '%s\n' "$STUB_COMMAND_STDOUT"
fi
if [[ -n ${STUB_COMMAND_STDERR:-} ]]; then
    printf '%s\n' "$STUB_COMMAND_STDERR" >&2
fi
exit "${STUB_COMMAND_EXIT:-0}"
STUB

chmod 0755 -- stubs/systemctl stubs/journalctl stubs/unshare stubs/fake-installer "$pods_client"

# Every real tool that touches systemd, the journal or user namespaces must be shadowed inside the fixture first.
for stub_name in systemctl journalctl unshare fake-installer; do
    resolved=$(PATH="$fixture/stubs:$PATH" command -v "$stub_name")
    [[ $resolved == "$fixture/stubs/$stub_name" ]] || fail "$stub_name resolved to $resolved, not $fixture/stubs/$stub_name"
done

[[ -x $helper ]] || fail "missing executable helper: $helper"

# Runs the helper with stubbed tools; callers set STUB_* overrides when testing failure paths.
run_helper() {
    local github_actions=$1 userns_value=$2 unshare_status=$3
    shift 3
    : > step.out
    : > step.err
    : > commands.log
    : > arguments.log
    local userns_path=$absent_userns_file
    if [[ $userns_value != __ABSENT__ ]]; then
        printf '%s\n' "$userns_value" > "$userns_file"
        userns_path=$userns_file
    fi
    status=0
    local environment_arguments=(
        -u BASH_ENV
        HOME="$fixture/home"
        PATH="$fixture/stubs:$PATH"
        USER_UNIT_START_USERNS_FILE="$userns_path"
        STUB_UNSHARE_STATUS="$unshare_status"
        STUB_COMMAND_EXIT="${STUB_COMMAND_EXIT:-0}"
        STUB_COMMAND_STDOUT="${STUB_COMMAND_STDOUT:-}"
        STUB_COMMAND_STDERR="${STUB_COMMAND_STDERR:-}"
        STUB_PODS_EXIT="${STUB_PODS_EXIT:-0}"
        STUB_PODS_STDOUT="${STUB_PODS_STDOUT-$healthy_reply}"
        STUB_PODS_STDERR="${STUB_PODS_STDERR:-}"
        STUB_STATUS_EXIT="${STUB_STATUS_EXIT:-0}"
        STUB_STATUS_STDOUT="${STUB_STATUS_STDOUT:-}"
        STUB_STATUS_STDERR="${STUB_STATUS_STDERR:-}"
        STUB_JOURNAL_EXIT="${STUB_JOURNAL_EXIT:-0}"
        STUB_JOURNAL_STDOUT="${STUB_JOURNAL_STDOUT:-}"
        STUB_JOURNAL_STDERR="${STUB_JOURNAL_STDERR:-}"
    )
    if [[ $github_actions == __UNSET__ ]]; then
        environment_arguments=(-u GITHUB_ACTIONS "${environment_arguments[@]}")
    else
        environment_arguments+=(GITHUB_ACTIONS="$github_actions")
    fi
    env "${environment_arguments[@]}" bash "$helper" "$@" > step.out 2> step.err || status=$?
}

# Fails unless every given line appears whole in the file, each after the one before it.
assert_lines_in_order() {
    local file=$1 previous=0 number expected_line
    shift
    for expected_line in "$@"; do
        # Sample grep -nFx output: "2:user-unit-start: control unshare --user --map-root-user true exited 1".
        number=$(grep -nFx -- "$expected_line" "$file" | head -n 1 | cut -d: -f1 || true)
        [[ -n $number ]] || fail "missing line in $file: $expected_line"
        ((number > previous)) || fail "line out of order in $file: $expected_line"
        previous=$number
    done
}

printf '%s\n' 'Testing refusal when GITHUB_ACTIONS is unset or false'
run_helper __UNSET__ 1 1 restricted fake-installer --from-source
((status != 0)) || fail 'helper did not refuse when GITHUB_ACTIONS was unset'
grep -Fq 'user-unit-start:' step.err || fail 'missing script name in GITHUB_ACTIONS refusal'
grep -Fq 'GitHub Actions' step.err || fail 'missing GitHub Actions reason in refusal'
[[ ! -s commands.log ]] || fail 'helper ran commands despite unset GITHUB_ACTIONS'

run_helper false 1 1 restricted fake-installer --from-source
((status != 0)) || fail 'helper did not refuse when GITHUB_ACTIONS=false'
[[ ! -s commands.log ]] || fail 'helper ran commands despite GITHUB_ACTIONS=false'

printf '%s\n' 'Testing wrong argument counts, a bad host state and an empty command'
run_helper true 1 1
((status == usage_exit)) || fail "expected exit $usage_exit with no arguments, got $status"
grep -Fq 'Usage:' step.err || fail 'missing Usage line with no arguments'
[[ ! -s commands.log ]] || fail 'helper ran commands despite missing arguments'

run_helper true 1 1 restricted
((status == usage_exit)) || fail "expected exit $usage_exit with no command, got $status"
[[ ! -s commands.log ]] || fail 'helper ran commands despite missing command'

run_helper true 1 1 Restricted fake-installer
((status == usage_exit)) || fail "expected exit $usage_exit with a bad host state, got $status"
grep -Fq 'restricted|unrestricted' step.err || fail 'Usage line did not name the two host states'
[[ ! -s commands.log ]] || fail 'helper ran commands despite a bad host state'

run_helper true 1 1 restricted ''
((status == usage_exit)) || fail "expected exit $usage_exit with an empty command, got $status"
grep -Fq 'Usage:' step.err || fail 'missing Usage line with an empty command'
[[ ! -s commands.log ]] || fail 'helper ran commands despite an empty command'

printf '%s\n' 'Testing a restricted host with a succeeding command and agreeing control'
run_helper true 1 1 restricted fake-installer --from-source 'two words'
((status == 0)) || fail "expected exit 0 on restricted host, got $status"
expected_stdout=$(printf '%s\n' \
    'host_state=restricted' \
    "$userns_file=1" \
    "pods_status=$healthy_reply")
[[ $(< step.out) == "$expected_stdout" ]] || fail "unexpected stdout on restricted host: $(< step.out)"
expected_stderr=$(printf '%s\n' \
    'user-unit-start: fake-installer --from-source two words succeeded (exit 0)' \
    "$control_line 1")
[[ $(< step.err) == "$expected_stderr" ]] || fail "unexpected stderr on restricted host: $(< step.err)"
expected_arguments=$(printf '%s\n' '--from-source' 'two words')
[[ $(< arguments.log) == "$expected_arguments" ]] || fail "command arguments were not forwarded whole: $(< arguments.log)"
assert_lines_in_order commands.log \
    'fake-installer' \
    'pods status' \
    'unshare --user --map-root-user true'
! grep -Fq 'journalctl' commands.log || fail 'journalctl ran despite a succeeding command'
! grep -Fq 'systemctl' commands.log || fail 'systemctl ran despite a succeeding command'

printf '%s\n' 'Testing an unrestricted host with a succeeding command and agreeing control'
run_helper true 0 0 unrestricted fake-installer --from-source
((status == 0)) || fail "expected exit 0 on unrestricted host, got $status"
expected_stdout=$(printf '%s\n' \
    'host_state=unrestricted' \
    "$userns_file=0" \
    "pods_status=$healthy_reply")
[[ $(< step.out) == "$expected_stdout" ]] || fail "unexpected stdout on unrestricted host: $(< step.out)"
expected_stderr=$(printf '%s\n' \
    'user-unit-start: fake-installer --from-source succeeded (exit 0)' \
    "$control_line 0")
[[ $(< step.err) == "$expected_stderr" ]] || fail "unexpected stderr on unrestricted host: $(< step.err)"

printf '%s\n' 'Testing a readback that disagrees with the stated host state'
# Sample case line: "restricted 0 1 1" is the stated state, the value read back, the value that state needs and an agreeing control status.
for case_line in 'restricted 0 1 1' 'unrestricted 1 0 0' 'restricted __ABSENT__ 1 1' 'unrestricted __ABSENT__ 0 0'; do
    read -r stated value needed control_status <<< "$case_line"
    run_helper true "$value" "$control_status" "$stated" fake-installer --from-source
    shown=$value
    read_path=$userns_file
    if [[ $value == __ABSENT__ ]]; then
        shown=absent
        read_path=$absent_userns_file
    fi
    ((status == wrong_host_exit)) || fail "expected exit $wrong_host_exit for $stated with readback $shown, got $status"
    grep -Fxq "$read_path=$shown" step.out || fail "missing readback line $shown for $stated"
    grep -Fxq "user-unit-start: host state $stated needs $read_path=$needed, read $shown" step.err || fail "missing readback mismatch line for $stated with $shown"
    [[ ! -s commands.log ]] || fail "helper ran commands for $stated with readback $shown"
done

printf '%s\n' 'Testing a succeeding command whose installed client status call fails'
STUB_PODS_EXIT=$daemon_unavailable_exit STUB_PODS_STDOUT='' STUB_PODS_STDERR='Could not connect to the pods daemon' \
    STUB_STATUS_STDOUT='podsd.service - pods AirPods daemon' \
    STUB_JOURNAL_STDOUT='podsd.service: Main process exited, code=dumped, status=6/ABRT' \
    run_helper true 1 1 restricted fake-installer --from-source
((status == 1)) || fail "expected exit 1 when pods status failed after a succeeding command, got $status"
expected_stdout=$(printf '%s\n' \
    'host_state=restricted' \
    "$userns_file=1" \
    'podsd.service - pods AirPods daemon' \
    'podsd.service: Main process exited, code=dumped, status=6/ABRT')
[[ $(< step.out) == "$expected_stdout" ]] || fail "unexpected stdout when pods status failed: $(< step.out)"
expected_stderr=$(printf '%s\n' \
    'user-unit-start: fake-installer --from-source succeeded (exit 0)' \
    'Could not connect to the pods daemon' \
    "user-unit-start: $pods_client status failed (exit $daemon_unavailable_exit)" \
    "$control_line 1")
[[ $(< step.err) == "$expected_stderr" ]] || fail "unexpected stderr when pods status failed: $(< step.err)"
assert_lines_in_order commands.log \
    'fake-installer' \
    'pods status' \
    "systemctl --user status $unit_name --no-pager" \
    "journalctl --user -u $unit_name --no-pager -n $journal_lines" \
    'unshare --user --map-root-user true'

printf '%s\n' 'Testing a failing command with diagnostics and an agreeing control'
STUB_COMMAND_EXIT=$command_fail_exit \
    STUB_COMMAND_STDERR='pods: podsd.service failed health check. See journalctl --user -u podsd.service' \
    STUB_STATUS_EXIT=0 \
    STUB_STATUS_STDOUT='podsd.service - pods AirPods daemon' \
    STUB_JOURNAL_EXIT=0 \
    STUB_JOURNAL_STDOUT='podsd.service: Main process exited, code=exited, status=218/CAPABILITIES' \
    run_helper true 1 1 restricted fake-installer --from-source
((status == command_fail_exit)) || fail "expected exit $command_fail_exit from failing command, got $status"
assert_lines_in_order step.out \
    'host_state=restricted' \
    "$userns_file=1" \
    'podsd.service - pods AirPods daemon' \
    'podsd.service: Main process exited, code=exited, status=218/CAPABILITIES'
assert_lines_in_order step.err \
    'pods: podsd.service failed health check. See journalctl --user -u podsd.service' \
    "user-unit-start: fake-installer --from-source failed (exit $command_fail_exit)" \
    "$control_line 1"
! grep -Fq "systemctl --user status $unit_name exited" step.err || fail 'succeeding systemctl status printed an error line'
! grep -Fq "journalctl --user -u $unit_name exited" step.err || fail 'succeeding journalctl printed an error line'
! grep -Fq 'user-unit-start: host is not' step.err || fail 'agreeing control was reported as a wrong host'
assert_lines_in_order commands.log \
    'fake-installer' \
    "systemctl --user status $unit_name --no-pager" \
    "journalctl --user -u $unit_name --no-pager -n $journal_lines" \
    'unshare --user --map-root-user true'
! grep -Fq 'pods status' commands.log || fail 'pods status ran despite a failing command'

printf '%s\n' 'Testing a failing command when systemctl status fails after rollback'
STUB_COMMAND_EXIT=$command_fail_exit \
    STUB_STATUS_EXIT=$not_found_exit \
    STUB_STATUS_STDERR='Unit podsd.service could not be found.' \
    STUB_JOURNAL_EXIT=0 \
    STUB_JOURNAL_STDOUT='podsd.service: Main process exited, code=exited, status=218/CAPABILITIES' \
    run_helper true 1 1 restricted fake-installer --from-source
((status == command_fail_exit)) || fail "expected exit $command_fail_exit when systemctl status failed, got $status"
grep -Fq 'status=218/CAPABILITIES' step.out || fail 'journal output was lost after systemctl status failure'
assert_lines_in_order step.err \
    "user-unit-start: fake-installer --from-source failed (exit $command_fail_exit)" \
    'Unit podsd.service could not be found.' \
    "user-unit-start: systemctl --user status $unit_name exited $not_found_exit" \
    "$control_line 1"
! grep -Fq "journalctl --user -u $unit_name exited" step.err || fail 'succeeding journalctl printed an error line'

printf '%s\n' 'Testing a failing command when journalctl fails'
STUB_COMMAND_EXIT=$command_fail_exit \
    STUB_STATUS_EXIT=0 \
    STUB_STATUS_STDOUT='podsd.service - pods AirPods daemon' \
    STUB_JOURNAL_EXIT=1 \
    STUB_JOURNAL_STDERR='No journal files were found.' \
    run_helper true 1 1 restricted fake-installer --from-source
((status == command_fail_exit)) || fail "expected exit $command_fail_exit when journalctl failed, got $status"
assert_lines_in_order step.err \
    "user-unit-start: fake-installer --from-source failed (exit $command_fail_exit)" \
    'No journal files were found.' \
    "user-unit-start: journalctl --user -u $unit_name exited 1" \
    "$control_line 1"
! grep -Fq "systemctl --user status $unit_name exited" step.err || fail 'succeeding systemctl status printed an error line'

printf '%s\n' 'Testing a control that disagrees with the stated host state after success'
run_helper true 1 0 restricted fake-installer --from-source
((status == wrong_host_exit)) || fail "expected exit $wrong_host_exit when control was allowed on restricted host, got $status"
assert_lines_in_order step.err \
    'user-unit-start: fake-installer --from-source succeeded (exit 0)' \
    "$control_line 0" \
    'user-unit-start: host is not restricted: the control was given capabilities in a new user namespace, so the run proved nothing'

run_helper true 0 1 unrestricted fake-installer --from-source
((status == wrong_host_exit)) || fail "expected exit $wrong_host_exit when control was refused on unrestricted host, got $status"
assert_lines_in_order step.err \
    'user-unit-start: fake-installer --from-source succeeded (exit 0)' \
    "$control_line 1" \
    'user-unit-start: host is not unrestricted: the control was refused in a new user namespace, so the run proved nothing'

printf '%s\n' 'Testing a control that disagrees with the stated host state after failure'
STUB_COMMAND_EXIT=$command_fail_exit \
    run_helper true 1 0 restricted fake-installer --from-source
((status == wrong_host_exit)) || fail "expected exit $wrong_host_exit for failed command on unrestricted host claiming restricted, got $status"
assert_lines_in_order step.err \
    "user-unit-start: fake-installer --from-source failed (exit $command_fail_exit)" \
    "$control_line 0" \
    'user-unit-start: host is not restricted: the control was given capabilities in a new user namespace, so the run proved nothing'

STUB_COMMAND_EXIT=$command_fail_exit \
    run_helper true 0 1 unrestricted fake-installer --from-source
((status == wrong_host_exit)) || fail "expected exit $wrong_host_exit for failed command on restricted host claiming unrestricted, got $status"
assert_lines_in_order step.err \
    "user-unit-start: fake-installer --from-source failed (exit $command_fail_exit)" \
    "$control_line 1" \
    'user-unit-start: host is not unrestricted: the control was refused in a new user namespace, so the run proved nothing'

printf '%s\n' 'User unit start helper tests passed'
