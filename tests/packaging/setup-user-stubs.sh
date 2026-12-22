# shellcheck shell=bash
real_id=$(command -v id)
real_ln=$(command -v ln)
real_flock=$(command -v flock)
real_timeout=$(command -v timeout)
# The hung stubs below need a sleep that waits, unlike the stub sleep setup-user calls.
export TEST_REAL_SLEEP
TEST_REAL_SLEEP=$(command -v sleep)

cat > stubs/systemctl <<'STUB'
#!/bin/sh
set -eu
printf '%s\n' "systemctl $*" >> "$TEST_COMMANDS"
[ "$1" = --user ] || exit 3
units="$XDG_RUNTIME_DIR/units"
mkdir -p -- "$units"
# Deletes one unit state file, only from below the marked fixture.
remove_state() {
    case $TEST_FIXTURE in
        /?*) ;;
        *) exit 5 ;;
    esac
    case $1 in
        "$TEST_FIXTURE"/?*) ;;
        *) exit 5 ;;
    esac
    [ -f "$TEST_FIXTURE/.pods-setup-user-fixture" ] || exit 5
    rm -f -- "$1"
}
case "$2" in
    daemon-reload) [ -z "${PODS_TEST_RELOAD_FAIL:-}" ] ;;
    is-enabled)
        if [ "$3" = --quiet ]; then
            test -f "$units/$4.enabled"
        elif [ -f "$units/$3.masked" ]; then
            printf 'masked\n'
            exit 1
        elif [ -f "$units/$3.masked-runtime" ]; then
            printf 'masked-runtime\n'
            exit 1
        elif [ -f "$units/$3.enabled" ]; then
            printf 'enabled\n'
        else
            printf 'disabled\n'
            exit 1
        fi
        ;;
    enable) [ ! -f "$units/$3.masked" ] && [ ! -f "$units/$3.masked-runtime" ] && touch "$units/$3.enabled" ;;
    disable)
        if [ "$3" = --now ]; then
            remove_state "$units/$4.enabled"
            # The unit is disabled first, then its stop fails.
            [ -z "${PODS_TEST_STOP_FAIL:-}" ]
            remove_state "$units/$4.active"
        else
            remove_state "$units/$3.enabled"
        fi
        ;;
    start|restart)
        if [ "$3" = podsd.service ]; then
            state_dir="${XDG_STATE_HOME:-$HOME/.local/state}/pods"
            if [ -L "$state_dir" ]; then
                printf 'symlink\n' > "$units/podsd.service.state-dir"
            elif [ -d "$state_dir" ]; then
                stat -c '%a' -- "$state_dir" > "$units/podsd.service.state-dir"
            else
                printf 'missing\n' > "$units/podsd.service.state-dir"
            fi
        fi
        touch "$units/$3.active"
        ;;
    stop) remove_state "$units/$3.active" ;;
    show)
        # Answers show -p FragmentPath --value UNIT with the first unit file on the user search path.
        [ "$3 $4 $5" = '-p FragmentPath --value' ] || exit 4
        for fragment in "$XDG_CONFIG_HOME/systemd/user/$6" "$XDG_RUNTIME_DIR/systemd/user/$6" "$XDG_DATA_HOME/systemd/user/$6"; do
            if [ -e "$fragment" ] || [ -L "$fragment" ]; then
                printf '%s\n' "$fragment"
                exit 0
            fi
        done
        printf '/usr/lib/systemd/user/%s\n' "$6"
        ;;
    *) exit 4 ;;
esac
STUB
cat > stubs/pods <<'STUB'
#!/bin/sh
printf '%s\n' "pods $*" >> "$TEST_COMMANDS"
if [ -n "${PODS_TEST_SLOW_DEAD:-}" ]; then
    "$TEST_REAL_SLEEP" 1
    exit 1
fi
if [ "$1" != status ] || [ -n "${PODS_TEST_DEAD:-}" ] || [ ! -f "$XDG_RUNTIME_DIR/units/podsd.service.active" ]; then
    exit 1
fi
printf '{"connected":false,"schema_version":1}\n'
STUB
cat > stubs/timeout <<STUB
#!/bin/sh
printf '%s\\n' "timeout \$*" >> "\$TEST_COMMANDS"
exec $real_timeout "\$@"
STUB
cat > stubs/omarchy <<'STUB'
#!/bin/sh
printf '%s\n' "omarchy $*" >> "$TEST_COMMANDS"
# Hangs past every timeout and ignores SIGTERM, so only the kill after the grace period ends it.
if [ -n "${PODS_TEST_SHELL_HANG:-}" ]; then
    trap '' TERM
    exec "$TEST_REAL_SLEEP" 60
fi
[ -z "${PODS_TEST_SHELL_AWAY:-}" ]
STUB
cat > stubs/omarchy-shell <<'STUB'
#!/bin/sh
printf '%s\n' "omarchy-shell $*" >> "$TEST_COMMANDS"
# Hangs past every timeout, as a shell that stopped answering IPC does.
[ -z "${PODS_TEST_SHELL_HANG:-}" ] || exec "$TEST_REAL_SLEEP" 60
[ -z "${PODS_TEST_SHELL_AWAY:-}" ] || exit 1
if [ "$*" = 'shell putBarWidget superwhisper.pods {}' ]; then
    # The first answer is that of a shell still scanning its plugins.
    if [ -f "$XDG_RUNTIME_DIR/scanned" ]; then
        printf 'ok\n'
    else
        touch "$XDG_RUNTIME_DIR/scanned"
        printf 'not ready\n'
    fi
fi
STUB
cp -- "$root/tests/packaging/busctl-stub.sh" stubs/busctl
cat > stubs/gtk-update-icon-cache <<'STUB'
#!/bin/sh
printf '%s\n' "gtk-update-icon-cache $*" >> "$TEST_COMMANDS"
STUB
cat > stubs/sleep <<'STUB'
#!/bin/sh
exit 0
STUB
cat > stubs/id <<STUB
#!/bin/sh
if [ "\$1" = -u ] && [ -n "\${PODS_TEST_ROOT:-}" ]; then printf '0\n'; else exec $real_id "\$@"; fi
STUB
cat > stubs/ln <<STUB
#!/bin/sh
# Makes the link, then fails as a run stopped right after it would.
$real_ln "\$@" || exit
[ -z "\${PODS_TEST_STOP_AFTER_LINK:-}" ]
STUB
cat > stubs/flock <<STUB
#!/bin/sh
if [ -n "\${PODS_TEST_LOCK_FAIL:-}" ]; then exit 1; fi
exec $real_flock "\$@"
STUB
chmod 0755 -- stubs/*
