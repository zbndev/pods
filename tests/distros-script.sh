#!/usr/bin/env bash
# Runs the packaging step of distros.yml with stub Docker and package commands.
set -euo pipefail
shopt -s inherit_errexit
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
workflow=$root/.github/workflows/distros.yml
fixture_parent=$(realpath -e -- "${TMPDIR:-/tmp}")
fixture=$(mktemp -d "$fixture_parent/pods-distros-script.XXXXXX")
marker=.pods-distros-script-fixture
touch "$fixture/$marker"
cleanup() {
    if [[ $fixture == "$fixture_parent"/pods-distros-script.* && -f $fixture/$marker ]]; then
        rm -rf -- "$fixture"
    fi
}
trap cleanup EXIT
[[ $fixture == /?* && -f $fixture/$marker ]]
job_line='  packaging:'
job_indent='  '
run_line='        run: |'
script_indent='          '
open_prefix="${script_indent}docker run "
open_suffix=" bash -euc '"
close_line="          '"
# apt-get exits 100 on any error of its own.
apt_error=100
pull_error=125
fallback_error=126
primary_image=public.ecr.aws/docker/library/fedora:latest
fallback_image=docker.io/library/fedora:latest
tumbleweed_image=registry.opensuse.org/opensuse/tumbleweed:latest
strict_update='apt-get -o APT::Update::Error-Mode=any -o Acquire::Retries=3 -o Acquire::http::Timeout=15 update'
install_prefix='apt-get -o Acquire::Retries=3 -o Acquire::http::Timeout=15 install '
check_command='setpriv --reuid=10001 --regid=10001 --clear-groups bash /workspace/tests/packaging.sh --check-distro'
x86_mirror_1='http://azure.archive.ubuntu.com/ubuntu/'
x86_mirror_2='http://archive.ubuntu.com/ubuntu/'
arm_mirror_1='http://ports.ubuntu.com/ubuntu-ports/'
arm_mirror_2='http://mirror.leaseweb.net/ubuntu-ports/'

fail() {
    printf 'distros-script test: %s\n' "$*" >&2
    cat step.log commands.log >&2
    exit 1
}

# Sample lines are "  packaging:", "        run: |", and indented lines of the step body.
step_script() {
    local line in_job=false in_run=false found=false
    while IFS= read -r line || [[ -n $line ]]; do
        if [[ $in_run == true ]]; then
            if [[ $line == "$script_indent"* ]]; then
                printf '%s\n' "${line#"$script_indent"}"
            elif [[ $line =~ ^[[:blank:]]*$ ]]; then
                printf '\n'
            else
                in_run=false
            fi
        elif [[ $line == "$job_line" ]]; then
            in_job=true
        elif [[ $in_job == true && $line == "$job_indent"[![:space:]]* ]]; then
            in_job=false
        elif [[ $in_job == true && $line == "$run_line" ]]; then
            [[ $found == false ]] || return 1
            in_run=true
            found=true
        fi
    done < "$workflow"
    [[ $found == true ]]
}

# Sample lines are "  packaging:", "        run: |", a docker run line ending in "bash -euc '", the script, and "          '".
container_script() {
    local line in_job=false in_run=false in_script=false found=false
    while IFS= read -r line || [[ -n $line ]]; do
        if [[ $line == *"$open_suffix" ]]; then
            # The workflow must have exactly one Docker script opener in the packaging run block.
            [[ $in_script == false && $found == false && $in_job == true && $in_run == true && $line == "$open_prefix"* ]] || return 1
            in_script=true
        elif [[ $in_script == true ]]; then
            if [[ $line == "$close_line" ]]; then
                in_script=false
                found=true
            elif [[ $line == "$script_indent"* || $line =~ ^[[:blank:]]*$ ]]; then
                printf '%s\n' "$line"
            else
                return 1
            fi
        elif [[ $line == "$job_line" ]]; then
            in_job=true
        elif [[ $in_job == true && $line == "$job_indent"[![:space:]]* ]]; then
            in_job=false
            in_run=false
        elif [[ $in_job == true && $line == "$run_line" ]]; then
            in_run=true
        elif [[ $in_run == true && $line != "$script_indent"* && ! $line =~ ^[[:blank:]]*$ ]]; then
            in_run=false
        fi
    done < "$workflow"
    [[ $found == true && $in_script == false ]]
}

# Runs the container script from the fixture, so the relative stubs entry on PATH holds whatever TMPDIR is named; sets $status and $ran.
run_script() {
    local manager=$1 update_fails=$2 install_status=$3 sources_path=$4
    : > commands.log
    : > update-count
    status=0
    MANAGER=$manager UBUNTU_SOURCES=$sources_path STUB_UPDATE_FAILS=$update_fails \
        STUB_UPDATE_ERROR=$apt_error STUB_INSTALL_STATUS=$install_status \
        DISTROS_PASSWD_FILE=$fixture/passwd \
        TEST_COMMANDS=$fixture/commands.log TEST_UPDATE_COUNT=$fixture/update-count PATH="./stubs:$PATH" \
        bash -euc "$(< container.sh)" > step.log 2>&1 || status=$?
    mapfile -t ran < commands.log
}

write_ubuntu_sources() {
    local path=$1 main_uri=$2 security_uri=$3
    cat > "$path" <<SOURCES
## URIs: A URL to the repository
Types: deb
URIs: $main_uri
Suites: noble noble-updates noble-backports
Components: main universe restricted multiverse
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg

Types: deb
URIs: $security_uri
Suites: noble-security
Components: main universe restricted multiverse
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
SOURCES
}

check_ubuntu_sources() {
    local path=$1 expected_uri=$2
    local signed_count uri_count
    grep -Fq '## URIs: A URL to the repository' "$path" || fail "comment line was altered in $path"
    signed_count=$(grep -Fc 'Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg' "$path" || true)
    [[ $signed_count -eq 2 ]] || fail "expected 2 Signed-By lines in $path, got $signed_count"
    uri_count=$(grep -Fc "URIs: $expected_uri" "$path" || true)
    [[ $uri_count -eq 2 ]] || fail "expected 2 URIs lines set to $expected_uri in $path, got $uri_count"
}

# Runs the outer packaging step with stub docker and sleep; sets $status.
run_step() {
    local image=$1 fail_count=$2 fallback_status=${3:-0}
    : > commands.log
    : > pull-count
    status=0
    IMAGE=$image MANAGER=apt STUB_PULL_FAILS=$fail_count STUB_PULL_ERROR=$pull_error \
        STUB_FALLBACK_IMAGE=$fallback_image STUB_FALLBACK_STATUS=$fallback_status \
        TEST_COMMANDS=$fixture/commands.log TEST_PULL_COUNT=$fixture/pull-count PATH="./stubs:$PATH" \
        bash -eu step.sh > step.log 2>&1 || status=$?
}

check_step_commands() {
    printf '%s\n' "$@" | cmp -s -- - commands.log || fail 'the Docker and sleep calls did not match'
}

cd -- "$fixture"
: > step.log
: > commands.log
step_script > step.sh || fail "could not read the packaging step from $workflow"
container_script > container.sh || fail "could not read the container script from $workflow"
grep -Fq 'exec setpriv' container.sh || fail "could not read the container script from $workflow"
! grep -Fq 'mirror+file' container.sh || fail 'container script must not use apt mirror+file'
! grep -Fq '/etc/apt/mirrors.txt' container.sh || fail 'container script must not write /etc/apt/mirrors.txt'
! grep -Fq 'By-Hash' container.sh || fail 'container script must not alter Acquire::By-Hash'
mkdir -- stubs
cat > stubs/apt-get <<'STUB'
#!/usr/bin/env bash
# Sample line: "URIs: http://azure.archive.ubuntu.com/ubuntu/".
if [[ -n ${UBUNTU_SOURCES:-} && -f $UBUNTU_SOURCES ]]; then
    while IFS= read -r line; do
        if [[ $line == 'URIs: '* ]]; then
            printf 'uri %s\n' "${line#URIs: }" >> "$TEST_COMMANDS"
        fi
    done < "$UBUNTU_SOURCES"
fi
printf 'apt-get%s\n' "$(printf ' %q' "$@")" >> "$TEST_COMMANDS"
for argument in "$@"; do
    case $argument in
        update)
            count=$(< "$TEST_UPDATE_COUNT")
            count=$(( ${count:-0} + 1 ))
            printf '%s\n' "$count" > "$TEST_UPDATE_COUNT"
            if (( count <= STUB_UPDATE_FAILS )); then
                exit "$STUB_UPDATE_ERROR"
            fi
            exit 0
            ;;
        install) exit "$STUB_INSTALL_STATUS" ;;
    esac
done
STUB
cat > stubs/pacman <<'STUB'
#!/usr/bin/env bash
printf 'pacman%s\n' "$(printf ' %q' "$@")" >> "$TEST_COMMANDS"
STUB
cat > stubs/setpriv <<'STUB'
#!/usr/bin/env bash
if ! getent passwd 10001 >/dev/null; then
    printf 'uid 10001 has no passwd entry at setpriv\n' >&2
    exit 1
fi
printf 'setpriv%s\n' "$(printf ' %q' "$@")" >> "$TEST_COMMANDS"
STUB
cat > stubs/getent <<'STUB'
#!/usr/bin/env bash
[[ $* == 'passwd 10001' ]] || exit 1
# Sample passwd entry: pods-ci:x:10001:10001::/tmp:/bin/bash
grep -E '^[^:]+:[^:]*:10001:' "$DISTROS_PASSWD_FILE"
STUB
cat > stubs/docker <<'STUB'
#!/usr/bin/env bash
if [[ ${1:-} == pull ]]; then
    printf 'docker pull %s\n' "$2" >> "$TEST_COMMANDS"
    if [[ $2 == "$STUB_FALLBACK_IMAGE" ]]; then
        if [[ $STUB_FALLBACK_STATUS -ne 0 ]]; then
            printf 'docker: toomanyrequests: Rate exceeded\n' >&2
        fi
        exit "$STUB_FALLBACK_STATUS"
    fi
    count=$(< "$TEST_PULL_COUNT")
    count=$(( ${count:-0} + 1 ))
    printf '%s\n' "$count" > "$TEST_PULL_COUNT"
    if (( count <= STUB_PULL_FAILS )); then
        printf 'docker: toomanyrequests: Rate exceeded\n' >&2
        exit "$STUB_PULL_ERROR"
    fi
    exit 0
fi
[[ ${1:-} == run ]] || exit 2
# The final four arguments are IMAGE bash -euc SCRIPT.
printf 'docker run %s\n' "${@: -4:1}" >> "$TEST_COMMANDS"
STUB
cat > stubs/sleep <<'STUB'
#!/usr/bin/env bash
printf 'sleep %s\n' "$*" >> "$TEST_COMMANDS"
STUB
chmod 0755 -- stubs/apt-get stubs/pacman stubs/setpriv stubs/getent stubs/docker stubs/sleep

absent_sources=$fixture/absent.sources
ubuntu_sources=$fixture/ubuntu.sources
root_entry='root:x:0:0:root:/root:/bin/bash'
printf '%s\n' "$root_entry" > passwd

printf '%s\n' 'Testing a non-Ubuntu apt update that cannot fetch an index'
run_script apt 1 0 "$absent_sources"
[[ $status -eq $apt_error ]] || fail "the script ended with $status, not the update's $apt_error"
[[ ${#ran[@]} -eq 1 ]] || fail 'the script ran on after the failed update'
[[ ${ran[0]} == "$strict_update" ]] || fail "the update ran as '${ran[0]}', not '$strict_update'"

printf '%s\n' 'Testing a non-Ubuntu apt install that fails'
run_script apt 0 "$apt_error" "$absent_sources"
[[ $status -eq $apt_error ]] || fail "the script ended with $status, not the install's $apt_error"
[[ ${#ran[@]} -eq 2 && ${ran[1]} == "$install_prefix"* ]] || fail "the install ran as '${ran[1]:-}', not '${install_prefix}*'"

printf '%s\n' 'Testing a non-Ubuntu apt run with nothing wrong'
run_script apt 0 0 "$absent_sources"
[[ $status -eq 0 ]] || fail "the script ended with $status"
[[ ${#ran[@]} -eq 3 ]] || fail "the script ran ${#ran[@]} commands, not update, install and the packaging check"
[[ ${ran[0]} == "$strict_update" && ${ran[1]} == "$install_prefix"* ]] || fail 'update and install did not run in that order'
[[ ${ran[2]} == "$check_command" ]] || fail "the packaging check ran as '${ran[2]}'"
mapfile -t passwd_entries < passwd
[[ ${#passwd_entries[@]} -eq 2 && ${passwd_entries[0]} == "$root_entry" && ${passwd_entries[1]} == *:10001:10001:* ]] ||
    fail 'the script did not append a passwd entry for uid and gid 10001'

printf '%s\n' 'Testing that an existing uid 10001 passwd entry is kept'
existing_entry='existing:x:10001:20001::/var/empty:/bin/sh'
printf '%s\n' "$root_entry" "$existing_entry" > passwd
run_script apt 0 0 "$absent_sources"
[[ $status -eq 0 && ${ran[2]:-} == "$check_command" ]] || fail 'the packaging check did not run with an existing uid 10001'
printf '%s\n' "$root_entry" "$existing_entry" | cmp -s -- - passwd || fail 'the script changed a passwd file already containing uid 10001'

printf '%s\n' 'Testing an x86 Ubuntu run whose first mirror answers'
write_ubuntu_sources "$ubuntu_sources" 'http://archive.ubuntu.com/ubuntu/' 'http://security.ubuntu.com/ubuntu/'
run_script apt 0 0 "$ubuntu_sources"
[[ $status -eq 0 ]] || fail "the script ended with $status"
[[ ${#ran[@]} -eq 7 ]] || fail "expected 7 logged lines on first-mirror success, got ${#ran[@]}"
[[ ${ran[0]} == "uri $x86_mirror_1" && ${ran[1]} == "uri $x86_mirror_1" && ${ran[2]} == "$strict_update" ]] || fail 'x86 first mirror update did not match'
[[ ${ran[3]} == "uri $x86_mirror_1" && ${ran[4]} == "uri $x86_mirror_1" && ${ran[5]} == "$install_prefix"* ]] || fail 'x86 first mirror install did not match'
[[ ${ran[6]} == "$check_command" ]] || fail "the packaging check ran as '${ran[6]}'"
check_ubuntu_sources "$ubuntu_sources" "$x86_mirror_1"

printf '%s\n' 'Testing an x86 Ubuntu run that fails over to its second mirror'
write_ubuntu_sources "$ubuntu_sources" 'http://archive.ubuntu.com/ubuntu/' 'http://security.ubuntu.com/ubuntu/'
run_script apt 1 0 "$ubuntu_sources"
[[ $status -eq 0 ]] || fail "the script ended with $status after x86 mirror failover"
[[ ${#ran[@]} -eq 10 ]] || fail "expected 10 logged lines on x86 failover, got ${#ran[@]}"
[[ ${ran[0]} == "uri $x86_mirror_1" && ${ran[1]} == "uri $x86_mirror_1" && ${ran[2]} == "$strict_update" ]] || fail 'x86 first mirror attempt did not match'
[[ ${ran[3]} == "uri $x86_mirror_2" && ${ran[4]} == "uri $x86_mirror_2" && ${ran[5]} == "$strict_update" ]] || fail 'x86 second mirror attempt did not match'
[[ ${ran[6]} == "uri $x86_mirror_2" && ${ran[7]} == "uri $x86_mirror_2" && ${ran[8]} == "$install_prefix"* ]] || fail 'x86 install did not use the second mirror'
[[ ${ran[9]} == "$check_command" ]] || fail "the packaging check ran as '${ran[9]}'"
check_ubuntu_sources "$ubuntu_sources" "$x86_mirror_2"

printf '%s\n' 'Testing an x86 Ubuntu run when both mirrors fail'
write_ubuntu_sources "$ubuntu_sources" 'http://archive.ubuntu.com/ubuntu/' 'http://security.ubuntu.com/ubuntu/'
run_script apt 2 0 "$ubuntu_sources"
[[ $status -eq $apt_error ]] || fail "the script ended with $status, not $apt_error when both x86 mirrors failed"
[[ ${#ran[@]} -eq 6 ]] || fail "expected 6 logged lines when both x86 mirrors fail, got ${#ran[@]}"
[[ ${ran[0]} == "uri $x86_mirror_1" && ${ran[1]} == "uri $x86_mirror_1" && ${ran[2]} == "$strict_update" ]] || fail 'x86 first mirror attempt did not match'
[[ ${ran[3]} == "uri $x86_mirror_2" && ${ran[4]} == "uri $x86_mirror_2" && ${ran[5]} == "$strict_update" ]] || fail 'x86 second mirror attempt did not match'

printf '%s\n' 'Testing an ARM Ubuntu run that fails over to its second mirror'
write_ubuntu_sources "$ubuntu_sources" 'http://ports.ubuntu.com/ubuntu-ports/' 'http://ports.ubuntu.com/ubuntu-ports/'
run_script apt 1 0 "$ubuntu_sources"
[[ $status -eq 0 ]] || fail "the script ended with $status after ARM mirror failover"
[[ ${#ran[@]} -eq 10 ]] || fail "expected 10 logged lines on ARM failover, got ${#ran[@]}"
[[ ${ran[0]} == "uri $arm_mirror_1" && ${ran[1]} == "uri $arm_mirror_1" && ${ran[2]} == "$strict_update" ]] || fail 'ARM first mirror attempt did not match'
[[ ${ran[3]} == "uri $arm_mirror_2" && ${ran[4]} == "uri $arm_mirror_2" && ${ran[5]} == "$strict_update" ]] || fail 'ARM second mirror attempt did not match'
[[ ${ran[6]} == "uri $arm_mirror_2" && ${ran[7]} == "uri $arm_mirror_2" && ${ran[8]} == "$install_prefix"* ]] || fail 'ARM install did not use the second mirror'
[[ ${ran[9]} == "$check_command" ]] || fail "the packaging check ran as '${ran[9]}'"
check_ubuntu_sources "$ubuntu_sources" "$arm_mirror_2"

printf '%s\n' 'Testing an ARM Ubuntu run when both mirrors fail'
write_ubuntu_sources "$ubuntu_sources" 'http://ports.ubuntu.com/ubuntu-ports/' 'http://ports.ubuntu.com/ubuntu-ports/'
run_script apt 2 0 "$ubuntu_sources"
[[ $status -eq $apt_error ]] || fail "the script ended with $status, not $apt_error when both ARM mirrors failed"
[[ ${#ran[@]} -eq 6 ]] || fail "expected 6 logged lines when both ARM mirrors fail, got ${#ran[@]}"
[[ ${ran[0]} == "uri $arm_mirror_1" && ${ran[1]} == "uri $arm_mirror_1" && ${ran[2]} == "$strict_update" ]] || fail 'ARM first mirror attempt did not match'
[[ ${ran[3]} == "uri $arm_mirror_2" && ${ran[4]} == "uri $arm_mirror_2" && ${ran[5]} == "$strict_update" ]] || fail 'ARM second mirror attempt did not match'

printf '%s\n' 'Testing an Arch pacman run uses a full upgrade'
run_script pacman 0 0 "$absent_sources"
[[ $status -eq 0 ]] || fail "the pacman run ended with $status"
[[ ${#ran[@]} -eq 2 && ${ran[0]} == 'pacman -Syu '* ]] || fail "pacman ran as '${ran[0]:-}', not 'pacman -Syu ...'"
[[ ${ran[1]} == "$check_command" ]] || fail "the packaging check ran as '${ran[1]}'"

printf '%s\n' 'Testing an openSUSE image pull that fails all three tries'
run_step "$tumbleweed_image" 3
[[ $status -eq $pull_error ]] || fail "the step ended with $status, not the pull's $pull_error"
check_step_commands "docker pull $tumbleweed_image" 'sleep 5' \
    "docker pull $tumbleweed_image" 'sleep 10' "docker pull $tumbleweed_image"
grep -Fq 'Rate exceeded' step.log || fail 'the registry error was not preserved'

printf '%s\n' 'Testing an openSUSE image pull that recovers on the third try'
run_step "$tumbleweed_image" 2
[[ $status -eq 0 ]] || fail "the step ended with $status after a recovered pull"
check_step_commands "docker pull $tumbleweed_image" 'sleep 5' \
    "docker pull $tumbleweed_image" 'sleep 10' "docker pull $tumbleweed_image" "docker run $tumbleweed_image"

printf '%s\n' 'Testing a refused primary pull that succeeds at the fallback registry'
run_step "$primary_image" 3
[[ $status -eq 0 ]] || fail "the step ended with $status after registry failover"
check_step_commands "docker pull $primary_image" "docker pull $fallback_image" "docker run $fallback_image"
grep -Fxq "Pulled $fallback_image" step.log || fail 'the fallback registry success was not logged'

printf '%s\n' 'Testing an image pull that both registries refuse'
run_step "$primary_image" 3 "$fallback_error"
[[ $status -eq $fallback_error ]] || fail "the step ended with $status, not the last pull's $fallback_error"
check_step_commands "docker pull $primary_image" "docker pull $fallback_image" 'sleep 5' \
    "docker pull $primary_image" "docker pull $fallback_image" 'sleep 10' \
    "docker pull $primary_image" "docker pull $fallback_image"
grep -Fq 'Rate exceeded' step.log || fail 'the registry error was not preserved'

printf '%s\n' 'Testing an image pull that succeeds at the primary registry'
run_step "$primary_image" 0
[[ $status -eq 0 ]] || fail "the step ended with $status"
check_step_commands "docker pull $primary_image" "docker run $primary_image"
grep -Fxq "Pulled $primary_image" step.log || fail 'the primary registry success was not logged'

printf '%s\n' 'Distro script tests passed'
