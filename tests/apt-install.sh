#!/usr/bin/env bash
# Runs packaging/ci/apt-install.sh with stub sudo, timeout and apt-get inside its own fixture.
set -euo pipefail
shopt -s inherit_errexit
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
# shellcheck source=tests/strict-apt-updates.sh
source "$root/tests/strict-apt-updates.sh"
helper=$root/packaging/ci/apt-install.sh
fixture_parent=$(realpath -e -- "${TMPDIR:-/tmp}")
# A colon splits every PATH entry built from the fixture.
if [[ $fixture_parent == *:* ]]; then
    printf 'refusing to run with a colon in the temporary folder: %s\n' "$fixture_parent" >&2
    exit 1
fi
fixture=$(mktemp -d "$fixture_parent/pods-apt-install-test.XXXXXX")
marker=.pods-apt-install-test-fixture
touch "$fixture/$marker"
cleanup() {
    if [[ $fixture == /?* && $fixture == "$fixture_parent"/pods-apt-install-test.* && -f $fixture/$marker ]]; then
        rm -rf -- "$fixture"
    fi
}
trap cleanup EXIT
[[ $fixture == /?* && -f $fixture/$marker ]]

first_try_seconds=30
last_try_seconds=120
no_timeout_seconds=0
timeout_exit=124
apt_error_exit=100
usage_exit=2
strict_update_command='apt-get -o APT::Update::Error-Mode=any update'

fail() {
    printf 'apt-install test: %s\n' "$*" >&2
    if [[ -s $fixture/step.out ]]; then cat -- "$fixture/step.out" >&2; fi
    if [[ -s $fixture/step.err ]]; then cat -- "$fixture/step.err" >&2; fi
    if [[ -s $fixture/commands.log ]]; then cat -- "$fixture/commands.log" >&2; fi
    exit 1
}

cd -- "$fixture"
mkdir -p -- stubs
: > step.out
: > step.err
: > commands.log

export TEST_FIXTURE=$fixture
export TEST_STUBS=$fixture/stubs
export TEST_COMMANDS=$fixture/commands.log
export TEST_UPDATE_COUNT=$fixture/update-count
export TEST_DOWNLOAD_COUNT=$fixture/download-count

cat > stubs/sudo <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'sudo%s\n' "$(printf ' %s' "$@")" >> "$TEST_COMMANDS"
while [[ ${1:-} == [A-Za-z_]*=* ]]; do
    export "$1"
    shift
done
command_name=${1:-}
case $command_name in
    timeout|apt-get)
        resolved=$(command -v "$command_name")
        [[ $resolved == "$TEST_STUBS/$command_name" ]] || {
            printf 'sudo stub refused %s outside %s: %s\n' "$command_name" "$TEST_STUBS" "$resolved" >&2
            exit 98
        }
        ;;
    sed)
        target=${*: -1}
        [[ $target == "$TEST_FIXTURE"/* ]] || {
            printf 'sudo stub refused sed outside %s: %s\n' "$TEST_FIXTURE" "$target" >&2
            exit 98
        }
        ;;
esac
exec "$@"
STUB

cat > stubs/timeout <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'timeout%s\n' "$(printf ' %s' "$@")" >> "$TEST_COMMANDS"
shift
command_name=${1:-}
resolved=$(command -v "$command_name")
[[ $resolved == "$TEST_STUBS/$command_name" ]] || {
    printf 'timeout stub refused %s outside %s: %s\n' "$command_name" "$TEST_STUBS" "$resolved" >&2
    exit 98
}
exec "$@"
STUB

cat > stubs/apt-get <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'apt-get%s\n' "$(printf ' %s' "$@")" >> "$TEST_COMMANDS"
is_update=false
is_download_only=false
is_no_download=false
for arg in "$@"; do
    case $arg in
        update) is_update=true ;;
        --download-only) is_download_only=true ;;
        --no-download) is_no_download=true ;;
    esac
done
if [[ $is_update == true ]]; then
    count=$(< "$TEST_UPDATE_COUNT")
    count=$(( ${count:-0} + 1 ))
    printf '%s\n' "$count" > "$TEST_UPDATE_COUNT"
    # Sample value: "124 0" (space-separated exit codes per update call).
    read -ra statuses <<< "${STUB_UPDATE_STATUSES:-0}"
    exit "${statuses[$((count - 1))]:-0}"
fi
if [[ $is_download_only == true ]]; then
    count=$(< "$TEST_DOWNLOAD_COUNT")
    count=$(( ${count:-0} + 1 ))
    printf '%s\n' "$count" > "$TEST_DOWNLOAD_COUNT"
    # Sample value: "100 0" (space-separated exit codes per download-only call).
    read -ra statuses <<< "${STUB_DOWNLOAD_STATUSES:-0}"
    exit "${statuses[$((count - 1))]:-0}"
fi
if [[ $is_no_download == true ]]; then
    exit "${STUB_INSTALL_STATUS:-0}"
fi
printf 'apt-get stub saw unexpected arguments: %s\n' "$*" >&2
exit 99
STUB

chmod 0755 -- stubs/sudo stubs/timeout stubs/apt-get

# Every real system tool must be shadowed inside the fixture before the helper runs once.
for stub_name in sudo timeout apt-get; do
    resolved=$(PATH="$fixture/stubs:$PATH" command -v "$stub_name")
    [[ $resolved == "$fixture/stubs/$stub_name" ]] || fail "$stub_name resolved to $resolved, not $fixture/stubs/$stub_name"
done

[[ -x $helper ]] || fail "missing executable helper: $helper"
check_strict_apt_updates "$helper" 1

mirrors_file=$fixture/apt-mirrors.txt
absent_mirrors=$fixture/absent-mirrors.txt

write_mirrors() {
    printf 'http://us-west-2.ec2.archive.ubuntu.com/ubuntu/\tpriority:1\nhttps://archive.ubuntu.com/ubuntu/\tpriority:2\nhttps://security.ubuntu.com/ubuntu/\tpriority:3\n' > "$mirrors_file"
}

expected_mirrors_after_drop=$(printf 'https://archive.ubuntu.com/ubuntu/\tpriority:2\nhttps://security.ubuntu.com/ubuntu/\tpriority:3')

# Runs the helper with stubbed tools; sets $status and populates step.out, step.err and commands.log.
run_helper() {
    local list_path=$1 update_statuses=$2 download_statuses=$3 install_status=$4
    shift 4
    : > step.out
    : > step.err
    : > commands.log
    printf '0\n' > "$TEST_UPDATE_COUNT"
    printf '0\n' > "$TEST_DOWNLOAD_COUNT"
    status=0
    # BASH_ENV runs inside the helper's shell and could put the real sudo ahead of the stubs.
    env -u BASH_ENV PATH="$fixture/stubs:$PATH" APT_MIRROR_LIST="$list_path" \
        STUB_UPDATE_STATUSES="$update_statuses" STUB_DOWNLOAD_STATUSES="$download_statuses" \
        STUB_INSTALL_STATUS="$install_status" \
        bash "$helper" "$@" > step.out 2> step.err || status=$?
}

printf '%s\n' 'Testing invocation with no package arguments'
write_mirrors
run_helper "$mirrors_file" '0' '0' 0
((status == usage_exit)) || fail "expected exit $usage_exit with no arguments, got $status"
[[ -s step.err ]] || fail 'expected a usage message on stderr with no arguments'
[[ ! -s commands.log ]] || fail 'helper ran commands despite missing arguments'

printf '%s\n' 'Testing a healthy first try with a mirror list'
write_mirrors
original_mirrors=$(< "$mirrors_file")
run_helper "$mirrors_file" '0' '0' 0 pipewire pipewire-bin
((status == 0)) || fail "expected exit 0 on healthy first try, got $status"
[[ ! -s step.err ]] || fail 'unexpected stderr on healthy first try'
[[ $(< "$mirrors_file") == "$original_mirrors" ]] || fail 'healthy first try altered the mirror list'
expected_healthy=$(printf '%s\n' \
    "sudo timeout $first_try_seconds $strict_update_command" \
    "timeout $first_try_seconds $strict_update_command" \
    "$strict_update_command" \
    "sudo DEBIAN_FRONTEND=noninteractive timeout $first_try_seconds apt-get install --yes --no-install-recommends --download-only pipewire pipewire-bin" \
    "timeout $first_try_seconds apt-get install --yes --no-install-recommends --download-only pipewire pipewire-bin" \
    'apt-get install --yes --no-install-recommends --download-only pipewire pipewire-bin' \
    'sudo DEBIAN_FRONTEND=noninteractive apt-get install --yes --no-install-recommends --no-download pipewire pipewire-bin' \
    'apt-get install --yes --no-install-recommends --no-download pipewire pipewire-bin')
[[ $(< commands.log) == "$expected_healthy" ]] || fail 'unexpected command sequence on healthy first try'

printf '%s\n' 'Testing first-try update timeout (exit 124) followed by recovery'
write_mirrors
run_helper "$mirrors_file" "$timeout_exit 0" '0' 0 pipewire ffmpeg
((status == 0)) || fail "expected exit 0 after update timeout recovery, got $status"
grep -Fq 'retrying without it' step.err || fail 'missing retry notice on stderr after update timeout'
[[ $(< "$mirrors_file") == "$expected_mirrors_after_drop" ]] || fail 'priority:1 was not dropped cleanly after update timeout'
grep -Fxq "sudo timeout $last_try_seconds $strict_update_command" commands.log || fail "second try update did not use $last_try_seconds s"
grep -Fxq "sudo DEBIAN_FRONTEND=noninteractive timeout $last_try_seconds apt-get install --yes --no-install-recommends --download-only pipewire ffmpeg" commands.log || fail "second try download did not use $last_try_seconds s"
! grep -Fxq "sudo DEBIAN_FRONTEND=noninteractive timeout $first_try_seconds apt-get install --yes --no-install-recommends --download-only pipewire ffmpeg" commands.log || fail 'first try ran download after update failed'
grep -Fxq 'sudo DEBIAN_FRONTEND=noninteractive apt-get install --yes --no-install-recommends --no-download pipewire ffmpeg' commands.log || fail 'missing untimed install after update timeout recovery'

printf '%s\n' 'Testing first-try download timeout (exit 124) followed by recovery'
write_mirrors
run_helper "$mirrors_file" '0 0' "$timeout_exit 0" 0 pipewire ffmpeg
((status == 0)) || fail "expected exit 0 after download timeout recovery, got $status"
grep -Fq 'retrying without it' step.err || fail 'missing retry notice on stderr after download timeout'
[[ $(< "$mirrors_file") == "$expected_mirrors_after_drop" ]] || fail 'priority:1 was not dropped cleanly after download timeout'
expected_retry=$(printf '%s\n' \
    "sudo timeout $first_try_seconds $strict_update_command" \
    "timeout $first_try_seconds $strict_update_command" \
    "$strict_update_command" \
    "sudo DEBIAN_FRONTEND=noninteractive timeout $first_try_seconds apt-get install --yes --no-install-recommends --download-only pipewire ffmpeg" \
    "timeout $first_try_seconds apt-get install --yes --no-install-recommends --download-only pipewire ffmpeg" \
    'apt-get install --yes --no-install-recommends --download-only pipewire ffmpeg' \
    "sudo sed -i /\\tpriority:1\$/d $mirrors_file" \
    "sudo timeout $last_try_seconds $strict_update_command" \
    "timeout $last_try_seconds $strict_update_command" \
    "$strict_update_command" \
    "sudo DEBIAN_FRONTEND=noninteractive timeout $last_try_seconds apt-get install --yes --no-install-recommends --download-only pipewire ffmpeg" \
    "timeout $last_try_seconds apt-get install --yes --no-install-recommends --download-only pipewire ffmpeg" \
    'apt-get install --yes --no-install-recommends --download-only pipewire ffmpeg' \
    'sudo DEBIAN_FRONTEND=noninteractive apt-get install --yes --no-install-recommends --no-download pipewire ffmpeg' \
    'apt-get install --yes --no-install-recommends --no-download pipewire ffmpeg')
[[ $(< commands.log) == "$expected_retry" ]] || fail 'unexpected command sequence after download timeout recovery'

printf '%s\n' 'Testing first-try apt error (exit 100) followed by recovery'
write_mirrors
run_helper "$mirrors_file" '0 0' "$apt_error_exit 0" 0 minisign
((status == 0)) || fail "expected exit 0 after apt error recovery, got $status"
grep -Fq 'retrying without it' step.err || fail 'missing retry notice on stderr after apt error'
[[ $(< "$mirrors_file") == "$expected_mirrors_after_drop" ]] || fail 'priority:1 was not dropped cleanly after apt error'
grep -Fxq "sudo timeout $last_try_seconds $strict_update_command" commands.log || fail "second try update did not use $last_try_seconds s"
grep -Fxq "sudo DEBIAN_FRONTEND=noninteractive timeout $last_try_seconds apt-get install --yes --no-install-recommends --download-only minisign" commands.log || fail "second try download did not use $last_try_seconds s"
grep -Fxq 'sudo DEBIAN_FRONTEND=noninteractive apt-get install --yes --no-install-recommends --no-download minisign' commands.log || fail 'missing untimed install after apt error recovery'

printf '%s\n' 'Testing both tries timing out (exit 124)'
write_mirrors
run_helper "$mirrors_file" "$timeout_exit $timeout_exit" '0 0' 0 pipewire
((status == timeout_exit)) || fail "expected exit $timeout_exit when both tries time out, got $status"
grep -Fq "exit $timeout_exit" step.err || fail "stderr did not name exit $timeout_exit when both tries timed out"
! grep -Fq -- '--no-download' commands.log || fail '--no-download ran after both tries failed'
[[ $(< "$TEST_UPDATE_COUNT") == 2 ]] || fail "expected 2 update attempts, got $(< "$TEST_UPDATE_COUNT")"

printf '%s\n' 'Testing both tries failing with apt error (exit 100)'
write_mirrors
run_helper "$mirrors_file" '0 0' "$apt_error_exit $apt_error_exit" 0 no-such-package
((status == apt_error_exit)) || fail "expected exit $apt_error_exit when both tries fail, got $status"
grep -Fq "exit $apt_error_exit" step.err || fail "stderr did not name exit $apt_error_exit when both tries failed"
! grep -Fq -- '--no-download' commands.log || fail '--no-download ran after both downloads failed'
[[ $(< "$TEST_DOWNLOAD_COUNT") == 2 ]] || fail "expected 2 download attempts, got $(< "$TEST_DOWNLOAD_COUNT")"

printf '%s\n' 'Testing no mirror list (arm64 path, healthy)'
run_helper "$absent_mirrors" '0' '0' 0 pipewire zstd
((status == 0)) || fail "expected exit 0 with no mirror list, got $status"
expected_arm=$(printf '%s\n' \
    "sudo timeout $no_timeout_seconds $strict_update_command" \
    "timeout $no_timeout_seconds $strict_update_command" \
    "$strict_update_command" \
    "sudo DEBIAN_FRONTEND=noninteractive timeout $no_timeout_seconds apt-get install --yes --no-install-recommends --download-only pipewire zstd" \
    "timeout $no_timeout_seconds apt-get install --yes --no-install-recommends --download-only pipewire zstd" \
    'apt-get install --yes --no-install-recommends --download-only pipewire zstd' \
    'sudo DEBIAN_FRONTEND=noninteractive apt-get install --yes --no-install-recommends --no-download pipewire zstd' \
    'apt-get install --yes --no-install-recommends --no-download pipewire zstd')
[[ $(< commands.log) == "$expected_arm" ]] || fail 'unexpected command sequence with no mirror list'

printf '%s\n' 'Testing no mirror list (arm64 path, failing)'
run_helper "$absent_mirrors" "$apt_error_exit" '0' 0 pipewire zstd
((status == apt_error_exit)) || fail "expected exit $apt_error_exit on arm64 failure, got $status"
[[ $(< "$TEST_UPDATE_COUNT") == 1 ]] || fail "expected 1 update attempt with no mirror list, got $(< "$TEST_UPDATE_COUNT")"
! grep -Fq -- '--no-download' commands.log || fail '--no-download ran after arm64 update failed'

printf '%s\n' 'Testing a missing package at the final --no-download step'
write_mirrors
run_helper "$mirrors_file" '0' '0' "$apt_error_exit" pipewire
((status == apt_error_exit)) || fail "expected exit $apt_error_exit when --no-download fails, got $status"

printf '%s\n' 'Apt install helper tests passed'
