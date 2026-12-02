#!/usr/bin/env bash
# Runs a user-unit install command under a verified user-namespace state and reports podsd.service.
set -euo pipefail

usage_exit=2
wrong_host_exit=1
unit_name=podsd.service
journal_lines=50
control_command=(unshare --user --map-root-user true)
# The test points this at a fixture file; the read path is printed so an override shows in the log.
userns_sysctl=${USER_UNIT_START_USERNS_FILE:-/proc/sys/kernel/apparmor_restrict_unprivileged_userns}

if [[ ${GITHUB_ACTIONS:-} != true ]]; then
    printf 'user-unit-start: refusing to run outside GitHub Actions (runs an install command against the caller home)\n' >&2
    exit 1
fi

if (($# < 2)) || [[ $1 != restricted && $1 != unrestricted ]] || [[ -z $2 ]]; then
    printf 'Usage: packaging/ci/user-unit-start.sh restricted|unrestricted COMMAND [ARGUMENT...]\n' >&2
    exit "$usage_exit"
fi

host_state=$1
shift
if [[ $host_state == restricted ]]; then
    expected_restrict=1
else
    expected_restrict=0
fi

printf 'host_state=%s\n' "$host_state"
if [[ -r $userns_sysctl ]]; then
    restrict=$(< "$userns_sysctl")
    printf '%s=%s\n' "$userns_sysctl" "$restrict"
else
    restrict=absent
    printf '%s=absent\n' "$userns_sysctl"
fi
if [[ $restrict != "$expected_restrict" ]]; then
    printf 'user-unit-start: host state %s needs %s=%s, read %s\n' "$host_state" "$userns_sysctl" "$expected_restrict" "$restrict" >&2
    exit "$wrong_host_exit"
fi

pods_client=$HOME/.local/bin/pods

# The command runs before the control, so a wrong guess about the control never hides the command's result.
command_status=0
"$@" || command_status=$?
if ((command_status != 0)); then
    printf 'user-unit-start: %s failed (exit %d)\n' "$*" "$command_status" >&2
else
    printf 'user-unit-start: %s succeeded (exit 0)\n' "$*" >&2
    # install.sh keeps working for seconds after its health check, so a daemon that died since then fails here.
    client_status=0
    client_reply=$("$pods_client" status) || client_status=$?
    if ((client_status != 0)); then
        printf 'user-unit-start: %s status failed (exit %d)\n' "$pods_client" "$client_status" >&2
        command_status=1
    else
        printf 'pods_status=%s\n' "$client_reply"
    fi
fi
if ((command_status != 0)); then
    unit_status_exit=0
    systemctl --user status "$unit_name" --no-pager || unit_status_exit=$?
    if ((unit_status_exit != 0)); then
        printf 'user-unit-start: systemctl --user status %s exited %d\n' "$unit_name" "$unit_status_exit" >&2
    fi
    journal_exit=0
    journalctl --user -u "$unit_name" --no-pager -n "$journal_lines" || journal_exit=$?
    if ((journal_exit != 0)); then
        printf 'user-unit-start: journalctl --user -u %s exited %d\n' "$unit_name" "$journal_exit" >&2
    fi
fi

control_status=0
"${control_command[@]}" || control_status=$?
printf 'user-unit-start: control %s exited %d\n' "${control_command[*]}" "$control_status" >&2

if [[ $host_state == restricted ]] && ((control_status == 0)); then
    printf 'user-unit-start: host is not restricted: the control was given capabilities in a new user namespace, so the run proved nothing\n' >&2
    exit "$wrong_host_exit"
fi
if [[ $host_state == unrestricted ]] && ((control_status != 0)); then
    printf 'user-unit-start: host is not unrestricted: the control was refused in a new user namespace, so the run proved nothing\n' >&2
    exit "$wrong_host_exit"
fi
exit "$command_status"
