#!/usr/bin/env bash
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
fixture_parent=$(realpath -e -- "${TMPDIR:-/tmp}")
# A colon splits every PATH entry built from the fixture, so the machine's own commands would run in place of the stubs.
if [[ $fixture_parent == *:* ]]; then
    printf 'refusing to run with a colon in the temporary folder: %s\n' "$fixture_parent" >&2
    exit 1
fi
fixture=$(mktemp -d "$fixture_parent/pods-packaging.XXXXXX")
touch "$fixture/.pods-packaging-fixture"
server=
# shellcheck source=tests/packaging/bluez-bus.sh
source "$root/tests/packaging/bluez-bus.sh"
cleanup() {
    local result=$?
    if [[ -n $server ]]; then
        kill "$server" 2>/dev/null || true
        wait "$server" 2>/dev/null || true
    fi
    bluez_bus_stop
    if [[ $fixture == "$fixture_parent"/pods-packaging.* && -f $fixture/.pods-packaging-fixture ]]; then
        if ((result != 0)); then
            for log in "$fixture"/{result,commands,server}.log; do
                if [[ -f $log ]]; then cat -- "$log" >&2; fi
            done
        fi
        rm -rf -- "$fixture"
    fi
}
trap cleanup EXIT
[[ $fixture == /?* && -f $fixture/.pods-packaging-fixture ]]
printf 'Packaging fixture: %s\n' "$fixture"
cd -- "$fixture"
export HOME="$fixture/home"
export XDG_CONFIG_HOME="$HOME/config" XDG_DATA_HOME="$HOME/data" XDG_STATE_HOME="$HOME/state"
export XDG_CACHE_HOME="$HOME/cache" XDG_RUNTIME_DIR="$fixture/runtime" TMPDIR="$fixture/tmp"
export TEST_COMMANDS="$fixture/commands.log"
distro_check=0
if [[ ${1:-} == --check-distro ]]; then
    distro_check=1
    PODS_SKIP_PACKAGES=0 "$root/packaging/dependencies.sh" check
fi
export PODS_SKIP_PACKAGES=1
export XDG_CURRENT_DESKTOP=GNOME
unset PODS_SKIP_SERVICE INVOCATION_ID
unset PODS_TEST_NO_BLUEZ PODS_TEST_MONITOR
mkdir -p -- "$HOME" "$XDG_RUNTIME_DIR" "$TMPDIR" "$XDG_CACHE_HOME" stubs
export PATH="$fixture/stubs:$PATH"
app="$XDG_DATA_HOME/pods/app"
install="$root/packaging/install.sh"
uninstall="$root/packaging/uninstall.sh"
plugin="$HOME/.config/omarchy/plugins"
unit="$XDG_CONFIG_HOME/systemd/user/podsd.service"
gnome_uuid=pods@superwhisper.com
gnome_link="$XDG_DATA_HOME/gnome-shell/extensions/$gnome_uuid"
plasma_id=com.superwhisper.pods
plasma_link="$XDG_DATA_HOME/plasma/plasmoids/$plasma_id"
plasma_source="$root/packaging/plasma-widget/$plasma_id"
status_icons="$XDG_DATA_HOME/icons/hicolor/scalable/status"
shadow="$XDG_DATA_HOME/systemd/user/podsd.service"
default_shadow="$HOME/.local/share/systemd/user/podsd.service"
marker='# >>> Pods: pods on PATH >>>'

expect_error() {
    local pattern=$1
    shift
    if "$@" > result.log 2>&1; then
        printf 'Expected failure from %s\n' "$*" >&2
        return 1
    fi
    grep -Fq -- "$pattern" result.log
}

# Deletes one file this suite made, only from below the marked fixture.
remove_fixture_file() {
    if [[ $1 != /?* || $1 != "$fixture/"* || ! -f $fixture/.pods-packaging-fixture ]]; then
        printf 'refusing to delete outside the fixture: %s\n' "$1" >&2
        return 1
    fi
    rm -- "$1"
}

# Deletes one tree this suite made, only when it also resolves below the marked fixture.
remove_fixture_tree() {
    local resolved
    resolved=$(realpath -m -- "$1") || resolved=
    if [[ $1 != "$fixture"/?* || $resolved != "$fixture"/?* || ! -f $fixture/.pods-packaging-fixture ]]; then
        printf 'refusing to delete outside the fixture: %s\n' "$1" >&2
        return 1
    fi
    rm -r -- "$1"
}

cat > stubs/systemctl <<'STUB'
#!/bin/sh
set -eu
printf '%s\n' "systemctl $*" >> "$TEST_COMMANDS"
[ "$1" = --user ] || exit 3
case "$2" in
    is-active|is-enabled) test -f "$XDG_RUNTIME_DIR/$4.${2#is-}" ;;
    enable) touch "$XDG_RUNTIME_DIR/$3.enabled" ;;
    start|restart)
        if [ "$3" = podsd.service ]; then
            state_dir="${XDG_STATE_HOME:-$HOME/.local/state}/pods"
            if [ -L "$state_dir" ]; then
                printf 'symlink\n' > "$XDG_RUNTIME_DIR/podsd.service.state-dir"
            elif [ -d "$state_dir" ]; then
                stat -c '%a' -- "$state_dir" > "$XDG_RUNTIME_DIR/podsd.service.state-dir"
            else
                printf 'missing\n' > "$XDG_RUNTIME_DIR/podsd.service.state-dir"
            fi
        fi
        readlink "$XDG_DATA_HOME/pods/app/current" >> "$TEST_COMMANDS" || true
        touch "$XDG_RUNTIME_DIR/$3.active"
        ;;
    stop) rm -f -- "$XDG_RUNTIME_DIR/$3.active" ;;
    disable)
        case "$3" in
            --now) rm -f -- "$XDG_RUNTIME_DIR/$4.active" "$XDG_RUNTIME_DIR/$4.enabled" ;;
            *) rm -f -- "$XDG_RUNTIME_DIR/$3.enabled" ;;
        esac
        ;;
    daemon-reload) ;;
    show)
        # Answers show -p FragmentPath --value UNIT with the first unit file on the user search path.
        [ "$3 $4 $5" = '-p FragmentPath --value' ] || exit 4
        for fragment in "$XDG_CONFIG_HOME/systemd/user/$6" "$XDG_RUNTIME_DIR/systemd/user/$6" \
            "$XDG_DATA_HOME/systemd/user/$6" "$HOME/.local/share/systemd/user/$6"; do
            if [ -e "$fragment" ] || [ -L "$fragment" ]; then
                printf '%s\n' "$fragment"
                exit 0
            fi
        done
        printf '\n'
        ;;
    *) exit 4 ;;
esac
STUB
cp -- "$root/tests/packaging/busctl-stub.sh" stubs/busctl
cat > stubs/omarchy <<'STUB'
#!/bin/sh
printf '%s\n' "omarchy $*" >> "$TEST_COMMANDS"
STUB
cat > stubs/omarchy-shell <<'STUB'
#!/bin/sh
printf '%s\n' "omarchy-shell $*" >> "$TEST_COMMANDS"
STUB
cat > stubs/gnome-extensions <<'STUB'
#!/bin/sh
printf '%s\n' "gnome-extensions $*" >> "$TEST_COMMANDS"
test "${PODS_TEST_GNOME_ENABLE_FAIL:-0}" != 1
STUB
cat > stubs/plasmashell <<'STUB'
#!/bin/sh
exit 0
STUB
cat > stubs/gtk-update-icon-cache <<'STUB'
#!/bin/sh
printf '%s\n' "gtk-update-icon-cache $*" >> "$TEST_COMMANDS"
STUB
# The machine's own pacman must never answer the installers' package checks.
cat > stubs/pacman <<'STUB'
#!/bin/sh
exit 1
STUB
chmod 0755 -- stubs/*

write_binary() {
    local path=$1 version=$2 status=$3
    printf '#!/bin/sh\nversion="%s"\nstatus=\x27%s\x27\n' "$version" "$status" > "$path"
    cat >> "$path" <<'STUB'
case "$1" in
    --version) printf 'pods %s\n' "$version" ;;
    state-dir) printf '%s\n' "${PODS_TEST_STATE_DIR:-$XDG_STATE_HOME/pods}" ;;
    status) printf '%s\n' "$status" ;;
    *) exit 6 ;;
esac
STUB
    chmod 0755 -- "$path"
}

# A child bash, not a $( ) subshell that sources common.sh, keeps shellcheck -x -a free of SC2030 and SC2031.
version=$(bash -c 'source "$1/packaging/common.sh" && repo_version "$1"' _ "$root")
# Sample input: 1.0.1 gives the later fixture versions 1.1.0 and 1.2.0.
IFS=. read -r major minor _ <<< "$version"
upgrade=$major.$((minor + 1)).0
status='{"connected":false,"schema_version":1}'
arch=$(uname -m)
name="pods-linux-$arch-$version"
archive="$name.tar.zst"
write_binary "$fixture/pods-good" "$version" "$status"
write_binary "$fixture/pods-bad" "$upgrade" 'schema_version but no JSON'
write_binary "$fixture/pods-upgrade" "$upgrade" "$status"

# shellcheck source=tests/packaging/10-archive-and-licenses.sh
source "$root/tests/packaging/10-archive-and-licenses.sh"
# shellcheck source=tests/packaging/20-install-and-purge.sh
source "$root/tests/packaging/20-install-and-purge.sh"
# shellcheck source=tests/packaging/30-web-and-handover.sh
source "$root/tests/packaging/30-web-and-handover.sh"
# shellcheck source=tests/packaging/40-uninstall.sh
source "$root/tests/packaging/40-uninstall.sh"
# shellcheck source=tests/packaging/50-rollback-and-dependencies.sh
source "$root/tests/packaging/50-rollback-and-dependencies.sh"
# shellcheck source=tests/packaging/60-uutils-link-swap.sh
source "$root/tests/packaging/60-uutils-link-swap.sh"
printf '%s\n' 'Packaging tests passed'
