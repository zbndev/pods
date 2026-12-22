#!/usr/bin/env bash
# Runs packaging/package/setup-user against stub commands, in homes this test makes.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
setup_user="$root/packaging/package/setup-user"
fixture_parent=$(realpath -e -- "${TMPDIR:-/tmp}")
# A colon splits every PATH entry built from the fixture, so the machine's own commands would run in place of the stubs.
if [[ $fixture_parent == *:* ]]; then
    printf 'refusing to run with a colon in the temporary folder: %s\n' "$fixture_parent" >&2
    exit 1
fi
fixture=$(mktemp -d "$fixture_parent/pods-setup-user.XXXXXX")
touch "$fixture/.pods-setup-user-fixture"
export TEST_FIXTURE="$fixture"
# shellcheck source=tests/packaging/bluez-bus.sh
source "$root/tests/packaging/bluez-bus.sh"
cleanup() {
    local result=$?
    bluez_bus_stop
    if [[ $fixture == "$fixture_parent"/pods-setup-user.* && -f $fixture/.pods-setup-user-fixture ]]; then
        if ((result != 0)) && [[ -f $fixture/result.log ]]; then cat -- "$fixture/result.log" >&2; fi
        rm -rf -- "$fixture"
    fi
}
trap cleanup EXIT
[[ $fixture == /?* && -f $fixture/.pods-setup-user-fixture ]]
printf 'Setup-user fixture: %s\n' "$fixture"
cd -- "$fixture"
mkdir stubs
export PATH="$fixture/stubs:$PATH"
packaged_plugin=/usr/share/pods/plugin
web_unit="$root/packaging/systemd/podsd.service"
# 2000-01-01 00:00 UTC, older than any run of this suite.
known_mtime=946684800

# shellcheck source=tests/packaging/setup-user-stubs.sh
source "$root/tests/packaging/setup-user-stubs.sh"

new_home() {
    case_dir="$fixture/$1"
    mkdir -p -- "$case_dir/home" "$case_dir/runtime"
    chmod 0700 -- "$case_dir/runtime"
    export HOME="$case_dir/home" XDG_RUNTIME_DIR="$case_dir/runtime"
    export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"
    export XDG_STATE_HOME="$HOME/.local/state" XDG_CACHE_HOME="$HOME/.cache"
    export TEST_COMMANDS="$case_dir/commands.log"
    : > "$TEST_COMMANDS"
    unset PODS_TEST_DEAD PODS_TEST_SHELL_AWAY PODS_TEST_MONITOR PODS_TEST_ROOT PODS_TEST_RELOAD_FAIL PODS_TEST_STOP_FAIL \
        PODS_TEST_STOP_AFTER_LINK PODS_TEST_LOCK_FAIL PODS_TEST_NO_BLUEZ PODS_TEST_SHELL_HANG PODS_TEST_SLOW_DEAD
    units="$XDG_RUNTIME_DIR/units"
    omarchy_dir="$HOME/.config/omarchy"
    plugin_link="$omarchy_dir/plugins/superwhisper.pods"
    legacy_link="$omarchy_dir/plugins/io.github.thisisgm.omapods"
    pending="$XDG_CONFIG_HOME/pods/omarchy-widget.pending"
    setup_done="$XDG_CONFIG_HOME/pods/package-setup.done"
    app="$XDG_DATA_HOME/pods/app"
    status_icons="$XDG_DATA_HOME/icons/hicolor/scalable/status"
    home_unit="$XDG_CONFIG_HOME/systemd/user/podsd.service"
}

# Prints every path in the home, a link with its target and a file with its size.
listing() {
    (cd -- "$HOME" && find . -mindepth 1 \( -type l -printf '%p -> %l\n' -o -type f -printf '%p %s\n' -o -printf '%p/\n' \)) |
        LC_ALL=C sort
}

# Prints the listing, then every file's digest, so a rewrite that keeps the size shows too.
snapshot() {
    listing
    (cd -- "$HOME" && find . -type f -exec sha256sum -- {} +) | LC_ALL=C sort
}

show_state() {
    printf -- '--- %s: %s\n' "${case_dir##*/}" "$1"
    listing
}

run_setup() {
    "$setup_user" > "$fixture/result.log" 2>&1
}

calls() {
    grep -Fxc -- "$1" "$TEST_COMMANDS" || true
}

# A second run must leave the home exactly as it is and restart, enable or place nothing.
second_run_changes_nothing() {
    if [[ -f $setup_done ]]; then touch -d "@$known_mtime" -- "$setup_done"; fi
    snapshot > "$case_dir/before-second-run"
    : > "$TEST_COMMANDS"
    run_setup
    snapshot > "$case_dir/after-second-run"
    cmp -- "$case_dir/before-second-run" "$case_dir/after-second-run"
    if [[ -f $setup_done ]]; then [[ $(stat -c %Y -- "$setup_done") == "$known_mtime" ]]; fi
    [[ $(calls 'systemctl --user restart podsd.service') == 0 && $(calls 'systemctl --user enable podsd.service') == 0 ]]
    if grep -Eq 'disable|rescanPlugins|putBarWidget|gtk-update-icon-cache' "$TEST_COMMANDS"; then exit 1; fi
    printf -- '--- %s: a second run changed nothing\n' "${case_dir##*/}"
}

# setup-user is installed alone, without the installers' common.sh, so each line it repeats is held equal here.
same_line() {
    local theirs ours
    theirs=$(grep -F -- "$1" "$2") && ours=$(grep -F -- "$1" "$setup_user") && [[ $theirs == "$ours" ]] && return 0
    printf 'setup-user and %s no longer match on the line with: %s\n' "${2##*/}" "$1" >&2
    return 1
}

printf '%s\n' 'Case: a temporary folder with a colon is refused'
# Clearing the inherited environment blocks startup hooks, and the restricted PATH stops a missing refusal at mktemp.
mkdir -- "$fixture/co:lon" "$fixture/guard-path"
"$real_ln" -s -- "$(command -v dirname)" "$(command -v realpath)" "$fixture/guard-path/"
if /usr/bin/env -i TMPDIR="$fixture/co:lon" PATH="$fixture/guard-path" "$BASH" "$root/tests/setup-user.sh" > "$fixture/result.log" 2>&1; then exit 1; fi
printf 'refusing to run with a colon in the temporary folder: %s\n' "$fixture/co:lon" | cmp -- - "$fixture/result.log"

printf '%s\n' 'Case: the lines setup-user repeats from the installers still match them'
# shellcheck disable=SC2016
{
    same_line '[[ -e $1 || -L $1 ]]' "$root/packaging/common.sh"
    same_line 'readlink -- "$1") == "$2"' "$root/packaging/common.sh"
    same_line '-f $reference && ! -L $reference' "$root/packaging/common.sh"
    same_line 'expected=$(sha256sum < "$reference")' "$root/packaging/common.sh"
    same_line '$reply =~ \"schema_version\"' "$root/packaging/install.sh"
    same_line 'readonly web_exec_start=' "$root/packaging/common.sh"
    same_line 'grep -Fqx -- "$web_exec_start" "$1"' "$root/packaging/common.sh"
}

printf '%s\n' 'Case: a fresh home, run twice'
new_home fresh
mkdir -p -- "$omarchy_dir"
show_state before
run_setup
show_state after
[[ $(readlink -- "$plugin_link") == "$packaged_plugin" ]]
[[ $(< "$units/podsd.service.state-dir") == 700 ]]
[[ -d $XDG_STATE_HOME/pods && ! -L $XDG_STATE_HOME/pods && $(stat -c %a -- "$XDG_STATE_HOME/pods") == 700 ]]
[[ ! -e $pending && -f $setup_done && -f $units/podsd.service.enabled && -f $units/podsd.service.active ]]
[[ $(calls 'systemctl --user enable podsd.service') == 1 && $(calls 'systemctl --user restart podsd.service') == 1 ]]
[[ $(calls 'omarchy-shell -q shell rescanPlugins') == 1 ]]
[[ $(calls 'omarchy-shell shell putBarWidget superwhisper.pods {}') == 2 ]]
grep -Fq 'BlueZ experimental monitoring is off' "$fixture/result.log"
if grep -Fq 'Pods could not ask BlueZ about hci0' "$fixture/result.log"; then exit 1; fi
second_run_changes_nothing
grep -Fqx 'systemctl --user start podsd.service' "$TEST_COMMANDS"

printf '%s\n' 'Case: a home with the web installer copy, its icons and an edited icon'
new_home web
mkdir -p -- "$app/1.0.0/bin" "$app/1.0.0/plugin" "$app/1.0.0/icons" "$HOME/.local/bin" "${home_unit%/*}" \
    "$omarchy_dir/plugins" "$XDG_STATE_HOME/pods" "$status_icons" "$units"
printf 'web pods\n' > "$app/1.0.0/bin/pods"
ln -s -- 1.0.0 "$app/current"
for model in buds pro max; do
    cp -- "$root/packaging/icons/pods-$model-symbolic.svg" "$app/1.0.0/icons"
    cp -- "$root/packaging/icons/pods-$model-symbolic.svg" "$status_icons"
done
printf 'edited icon\n' > "$status_icons/pods-max-symbolic.svg"
cp -- "$web_unit" "$home_unit"
ln -s -- "$app/current/bin/pods" "$HOME/.local/bin/pods"
ln -s -- pods "$HOME/.local/bin/pods-ctl"
ln -s -- "$app/current/plugin" "$plugin_link"
printf 'keys\n' > "$XDG_STATE_HOME/pods/keys.json"
touch -- "$units/podsd.service.enabled" "$units/podsd.service.active"
export PODS_TEST_MONITOR=1
show_state before
run_setup
show_state after
[[ ! -e $home_unit ]]
backups=("$home_unit".before-package.*)
[[ ${#backups[@]} == 1 ]]
cmp -- "$web_unit" "${backups[0]}"
[[ ! -e $HOME/.local/bin/pods && ! -L $HOME/.local/bin/pods && ! -L $HOME/.local/bin/pods-ctl ]]
[[ $(readlink -- "$plugin_link") == "$packaged_plugin" && ! -e $pending ]]
[[ $(readlink -- "$app/current") == 1.0.0 && $(< "$app/1.0.0/bin/pods") == 'web pods' ]]
[[ $(< "$XDG_STATE_HOME/pods/keys.json") == keys ]]
[[ ! -e $status_icons/pods-buds-symbolic.svg && ! -e $status_icons/pods-pro-symbolic.svg ]]
[[ $(< "$status_icons/pods-max-symbolic.svg") == 'edited icon' ]]
grep -Fqx "gtk-update-icon-cache -q -t $XDG_DATA_HOME/icons/hicolor" "$TEST_COMMANDS"
[[ $(calls 'systemctl --user disable --now podsd.service') == 1 ]]
[[ $(calls 'systemctl --user enable podsd.service') == 1 && $(calls 'systemctl --user restart podsd.service') == 1 ]]
[[ $(calls 'omarchy-shell -q shell rescanPlugins') == 1 && $(calls 'omarchy-shell shell putBarWidget superwhisper.pods {}') == 0 ]]
if grep -Fq -e 'Pods could not ask BlueZ about hci0' -e 'BlueZ experimental monitoring' "$fixture/result.log"; then exit 1; fi
second_run_changes_nothing

printf '%s\n' 'Case: a web installer copy under a data folder reached through a symlink'
new_home web-linked-data
# The installers resolve the data folder before they make their links, as a dotfiles setup needs.
real_app="$HOME/dotfiles/share/pods/app"
mkdir -p -- "$real_app/1.0.0/bin" "$real_app/1.0.0/plugin" "$HOME/.local/bin" "${home_unit%/*}" "$omarchy_dir/plugins" "$units"
ln -s -- "$HOME/dotfiles/share" "$XDG_DATA_HOME"
ln -s -- 1.0.0 "$real_app/current"
cp -- "$web_unit" "$home_unit"
ln -s -- "$real_app/current/bin/pods" "$HOME/.local/bin/pods"
ln -s -- pods "$HOME/.local/bin/pods-ctl"
ln -s -- "$real_app/current/plugin" "$plugin_link"
touch -- "$units/podsd.service.enabled" "$units/podsd.service.active"
show_state before
run_setup
show_state after
[[ ! -e $HOME/.local/bin/pods && ! -L $HOME/.local/bin/pods && ! -L $HOME/.local/bin/pods-ctl ]]
[[ $(readlink -- "$plugin_link") == "$packaged_plugin" ]]
second_run_changes_nothing

printf '%s\n' 'Case: a web installer copy made under another data folder than the one set up with'
new_home web-old-data
old_app="$HOME/old-data/pods/app"
mkdir -p -- "$old_app/1.0.0/bin" "$HOME/.local/bin" "${home_unit%/*}" "$units"
printf 'web pods\n' > "$old_app/1.0.0/bin/pods"
ln -s -- 1.0.0 "$old_app/current"
cp -- "$web_unit" "$home_unit"
ln -s -- "$old_app/current/bin/pods" "$HOME/.local/bin/pods"
ln -s -- pods "$HOME/.local/bin/pods-ctl"
touch -- "$units/podsd.service.enabled" "$units/podsd.service.active"
show_state before
run_setup
show_state after
[[ ! -e $HOME/.local/bin/pods && ! -L $HOME/.local/bin/pods && ! -L $HOME/.local/bin/pods-ctl ]]
[[ $(< "$old_app/1.0.0/bin/pods") == 'web pods' ]]
second_run_changes_nothing

printf '%s\n' 'Case: an enabled web installer copy whose client folder cannot be written'
new_home web-client-read-only
mkdir -p -- "$app/1.0.0/bin" "$HOME/.local/bin" "${home_unit%/*}" "$units"
printf 'web pods\n' > "$app/1.0.0/bin/pods"
ln -s -- 1.0.0 "$app/current"
cp -- "$web_unit" "$home_unit"
ln -s -- "$app/current/bin/pods" "$HOME/.local/bin/pods"
ln -s -- pods "$HOME/.local/bin/pods-ctl"
touch -- "$units/podsd.service.enabled" "$units/podsd.service.active"
chmod 0555 -- "$HOME/.local/bin"
show_state before
if run_setup; then status=0; else status=1; fi
chmod 0755 -- "$HOME/.local/bin"
show_state after
[[ $status == 1 ]]
grep -Fq "cannot remove the web installer client link: $HOME/.local/bin/pods" "$fixture/result.log"
[[ $(calls 'systemctl --user disable --now podsd.service') == 0 ]]
cmp -- "$web_unit" "$home_unit"
[[ -f $units/podsd.service.enabled && -f $units/podsd.service.active ]]

printf '%s\n' 'Case: a pods link the user made to another client'
new_home own-client-link
mkdir -p -- "$HOME/.local/bin"
ln -s -- /opt/tools/pods "$HOME/.local/bin/pods"
ln -s -- pods "$HOME/.local/bin/pods-ctl"
show_state before
run_setup
show_state after
[[ $(readlink -- "$HOME/.local/bin/pods") == /opt/tools/pods && $(readlink -- "$HOME/.local/bin/pods-ctl") == pods ]]
second_run_changes_nothing

printf '%s\n' 'Case: a pods program the user put in the local bin folder'
new_home own-client-file
mkdir -p -- "$HOME/.local/bin"
printf 'my pods\n' > "$HOME/.local/bin/pods"
show_state before
run_setup
show_state after
[[ -f $HOME/.local/bin/pods && ! -L $HOME/.local/bin/pods && $(< "$HOME/.local/bin/pods") == 'my pods' ]]
second_run_changes_nothing

printf '%s\n' 'Case: a web installer copy whose daemon the user disabled'
new_home web-disabled
mkdir -p -- "${home_unit%/*}" "$omarchy_dir"
cp -- "$web_unit" "$home_unit"
run_setup
[[ ! -e $home_unit && ! -f $units/podsd.service.enabled && ! -f $units/podsd.service.active ]]
[[ $(calls 'systemctl --user enable podsd.service') == 0 ]]
grep -Fq 'podsd.service stays disabled' "$fixture/result.log"
second_run_changes_nothing

printf '%s\n' 'Case: the legacy plugin while the Omarchy shell is away, then back'
new_home legacy
mkdir -p -- "$legacy_link"
printf 'legacy plugin\n' > "$legacy_link/manifest.json"
export PODS_TEST_SHELL_AWAY=1
show_state before
run_setup
show_state 'after, shell away'
[[ ! -e $legacy_link ]]
grep -Fqx 'legacy plugin' "$omarchy_dir"/io.github.thisisgm.omapods.before-package.*/manifest.json
[[ $(readlink -- "$plugin_link") == "$packaged_plugin" && -f $pending ]]
[[ $(calls 'omarchy plugin disable io.github.thisisgm.omapods') == 1 ]]
grep -Fq 'could not disable io.github.thisisgm.omapods' "$fixture/result.log"
grep -Fq 'the bar widget will be placed the next time setup-user runs' "$fixture/result.log"
unset PODS_TEST_SHELL_AWAY
: > "$TEST_COMMANDS"
run_setup
show_state 'after, shell back'
[[ ! -e $pending && $(calls 'omarchy-shell shell putBarWidget superwhisper.pods {}') == 2 ]]
[[ $(calls 'systemctl --user restart podsd.service') == 0 ]]
second_run_changes_nothing

printf '%s\n' 'Case: hung Omarchy commands and a slow dead daemon end inside the unit budget'
new_home shell-hang
mkdir -p -- "$legacy_link"
export PODS_TEST_SHELL_HANG=1 PODS_TEST_SLOW_DEAD=1
# pods-setup.service budgets 71 s of waits, so a run past this bound has lost a timeout or a deadline.
run_bound_s=75
if "$real_timeout" "$run_bound_s" "$setup_user" > "$fixture/result.log" 2>&1; then status=0; else status=$?; fi
[[ $status == 1 ]]
grep -Fq 'podsd.service did not answer' "$fixture/result.log"
grep -Fq 'could not disable io.github.thisisgm.omapods' "$fixture/result.log"
grep -Fq 'the Omarchy shell did not rescan its plugins' "$fixture/result.log"
grep -Fq 'the bar widget will be placed the next time setup-user runs' "$fixture/result.log"
[[ ! -e $legacy_link && -f $pending && -f $units/podsd.service.active ]]
# Every attempt lasts at least 5 s or 1 s, so the 35 s and 25 s budgets stop far short of the 150 and 50 tries.
placements=$(calls 'omarchy-shell shell putBarWidget superwhisper.pods {}')
health_checks=$(calls 'pods status')
((placements >= 1 && placements <= 6 && health_checks >= 1 && health_checks <= 25))
for command in 'omarchy plugin disable io.github.thisisgm.omapods' 'omarchy-shell -q shell rescanPlugins' \
    'omarchy-shell shell putBarWidget superwhisper.pods {}'; do
    attempts=$(calls "$command")
    if ((attempts == 0)) || [[ $(calls "timeout --kill-after=2 5 $command") != "$attempts" ]]; then
        printf 'expected timeout --kill-after=2 5 on every %s call\n' "$command" >&2
        exit 1
    fi
done

printf '%s\n' 'Case: no Omarchy directory and a daemon that never answers'
new_home dead
export PODS_TEST_DEAD=1
show_state before
if run_setup; then exit 1; fi
show_state after
grep -Fq 'podsd.service did not answer. See journalctl --user -u podsd.service' "$fixture/result.log"
[[ ! -e $omarchy_dir && ! -L $plugin_link ]]
[[ $(calls 'systemctl --user enable podsd.service') == 1 ]]
if grep -q '^omarchy' "$TEST_COMMANDS"; then exit 1; fi

printf '%s\n' 'Case: the C++ daemon unit, its state and a linked legacy plugin'
new_home old-unit
old_unit="$XDG_CONFIG_HOME/systemd/user/librepods.service"
mkdir -p -- "${old_unit%/*}" "$XDG_CONFIG_HOME/librepods" "$XDG_STATE_HOME/librepods" "$omarchy_dir/plugins" "$units" \
    "$HOME/.local/bin"
printf '[Service]\n#ExecStart=%%h/.local/bin/librepods daemon\nExecStart=/usr/bin/librepods\n' > "$old_unit"
printf 'other binary\n' > "$HOME/.local/bin/librepods"
printf 'prefs\n' > "$XDG_CONFIG_HOME/librepods/prefs.json"
printf 'keys\n' > "$XDG_STATE_HOME/librepods/keys.json"
ln -s -- /nowhere/omapods "$legacy_link"
touch -- "$units/librepods.service.enabled" "$units/librepods.service.active"
show_state before
run_setup
show_state after
[[ ! -e $old_unit && -f $(printf '%s\n' "$old_unit".before-package.*) ]]
[[ ! -f $units/librepods.service.enabled && ! -f $units/librepods.service.active ]]
[[ $(< "$XDG_CONFIG_HOME/pods/prefs.json") == prefs && $(< "$XDG_STATE_HOME/pods/keys.json") == keys ]]
[[ ! -e $XDG_CONFIG_HOME/librepods && ! -e $XDG_STATE_HOME/librepods ]]
[[ ! -L $legacy_link && $(< "$HOME/.local/bin/librepods") == 'other binary' ]]
if compgen -G "$omarchy_dir/io.github.thisisgm.omapods.before-package.*" > /dev/null; then exit 1; fi
second_run_changes_nothing

printf '%s\n' 'Case: the Rust daemon unit and the binary it names'
new_home old-binary
old_unit="$XDG_DATA_HOME/systemd/user/librepods.service"
mkdir -p -- "${old_unit%/*}" "$HOME/.local/bin" "$units"
printf '[Service]\nExecStart=%%h/.local/bin/librepods daemon\n' > "$old_unit"
printf 'old binary\n' > "$HOME/.local/bin/librepods"
touch -- "$units/librepods.service.enabled" "$units/librepods.service.active"
run_setup
[[ ! -e $old_unit && ! -e $HOME/.local/bin/librepods ]]
[[ ! -f $units/librepods.service.enabled && ! -f $units/librepods.service.active ]]
second_run_changes_nothing

printf '%s\n' 'Case: the Rust daemon unit with a local bin folder linked out of the home'
new_home old-binary-linked-bin
old_unit="$XDG_DATA_HOME/systemd/user/librepods.service"
outside_bin="$case_dir/outside-bin"
mkdir -p -- "${old_unit%/*}" "$HOME/.local" "$outside_bin" "$units"
"$real_ln" -s -- "$outside_bin" "$HOME/.local/bin"
printf '[Service]\nExecStart=%%h/.local/bin/librepods daemon\n' > "$old_unit"
printf 'old binary\n' > "$outside_bin/librepods"
"$real_ln" -s -- librepods "$outside_bin/librepods-ctl"
touch -- "$units/librepods.service.enabled" "$units/librepods.service.active"
run_setup
[[ ! -e $old_unit && $(< "$outside_bin/librepods") == 'old binary' ]]
[[ $(readlink -- "$outside_bin/librepods-ctl") == librepods ]]

printf '%s\n' 'Case: the librepods-ctl link the Rust daemon installer made'
new_home old-ctl-link
mkdir -p -- "$HOME/.local/bin"
ln -s -- librepods "$HOME/.local/bin/librepods-ctl"
run_setup
[[ ! -e $HOME/.local/bin/librepods-ctl && ! -L $HOME/.local/bin/librepods-ctl ]]
second_run_changes_nothing

printf '%s\n' 'Case: a librepods-ctl the installers did not make'
new_home own-ctl-file
mkdir -p -- "$HOME/.local/bin"
printf 'my ctl\n' > "$HOME/.local/bin/librepods-ctl"
run_setup
[[ -f $HOME/.local/bin/librepods-ctl && ! -L $HOME/.local/bin/librepods-ctl ]]
[[ $(< "$HOME/.local/bin/librepods-ctl") == 'my ctl' ]]
new_home own-ctl-other-link
mkdir -p -- "$HOME/.local/bin"
ln -s -- /opt/librepods/librepods "$HOME/.local/bin/librepods-ctl"
run_setup
[[ $(readlink -- "$HOME/.local/bin/librepods-ctl") == /opt/librepods/librepods ]]

printf '%s\n' 'Case: the C++ daemon unit whose stop fails'
new_home old-unit-stop-fails
old_unit="$XDG_CONFIG_HOME/systemd/user/librepods.service"
mkdir -p -- "${old_unit%/*}" "$XDG_STATE_HOME/librepods" "$units"
printf '[Service]\nExecStart=/usr/bin/librepods\n' > "$old_unit"
printf 'keys\n' > "$XDG_STATE_HOME/librepods/keys.json"
touch -- "$units/librepods.service.enabled" "$units/librepods.service.active"
export PODS_TEST_STOP_FAIL=1
show_state before
if run_setup; then exit 1; fi
show_state after
grep -Fq "could not disable and stop librepods.service at $old_unit" "$fixture/result.log"
[[ -f $old_unit && -f $XDG_STATE_HOME/librepods/keys.json && ! -e $XDG_STATE_HOME/pods ]]
if compgen -G "$old_unit.before-package.*" > /dev/null; then exit 1; fi

printf '%s\n' 'Case: a first run stopped right after it linked the widget'
new_home widget-stopped
mkdir -p -- "$omarchy_dir"
export PODS_TEST_STOP_AFTER_LINK=1
show_state before
if run_setup; then exit 1; fi
show_state 'after, stopped'
unset PODS_TEST_STOP_AFTER_LINK
: > "$TEST_COMMANDS"
run_setup
show_state 'after, run again'
[[ $(readlink -- "$plugin_link") == "$packaged_plugin" && ! -e $pending ]]
[[ $(calls 'omarchy-shell shell putBarWidget superwhisper.pods {}') == 2 ]]
second_run_changes_nothing

printf '%s\n' 'Case: a first run stopped after the widget marker and before the link'
new_home marker-stopped
mkdir -p -- "$omarchy_dir" "${pending%/*}"
touch -- "$pending"
show_state before
run_setup
show_state after
[[ $(readlink -- "$plugin_link") == "$packaged_plugin" && ! -e $pending ]]
[[ $(calls 'omarchy-shell shell putBarWidget superwhisper.pods {}') == 2 ]]
second_run_changes_nothing

printf '%s\n' 'Case: a widget marker left behind and a plugin folder the user made since'
new_home marker-own-plugin
mkdir -p -- "$plugin_link" "${pending%/*}"
printf 'my plugin\n' > "$plugin_link/manifest.json"
touch -- "$pending"
show_state before
run_setup
show_state after
[[ -d $plugin_link && ! -L $plugin_link && $(< "$plugin_link/manifest.json") == 'my plugin' ]]
[[ $(calls 'omarchy-shell shell putBarWidget superwhisper.pods {}') == 0 ]]
second_run_changes_nothing

printf '%s\n' 'Case: a unit and a plugin folder the user made, above a web installer unit'
new_home own
data_unit="$XDG_DATA_HOME/systemd/user/podsd.service"
mkdir -p -- "${home_unit%/*}" "${data_unit%/*}" "$plugin_link" "$units"
printf '[Service]\nExecStart=/opt/pods/pods daemon\n' > "$home_unit"
cp -- "$home_unit" "$case_dir/own-unit"
cp -- "$web_unit" "$data_unit"
printf 'my plugin\n' > "$plugin_link/manifest.json"
touch -- "$units/podsd.service.enabled" "$units/podsd.service.active"
show_state before
run_setup
show_state after
cmp -- "$case_dir/own-unit" "$home_unit"
[[ $(calls 'systemctl --user disable --now podsd.service') == 0 ]]
[[ -f $units/podsd.service.enabled && -f $units/podsd.service.active ]]
[[ ! -e $data_unit && -f $(printf '%s\n' "$data_unit".before-package.*) ]]
[[ -d $plugin_link && ! -L $plugin_link && $(< "$plugin_link/manifest.json") == 'my plugin' && ! -e $pending ]]
grep -Fq "keeping $home_unit" "$fixture/result.log"
grep -Fq "keeping the existing plugin at $plugin_link" "$fixture/result.log"
[[ $(calls 'systemctl --user enable podsd.service') == 0 ]]
[[ $(calls 'systemctl --user start podsd.service') == 0 && $(calls 'systemctl --user restart podsd.service') == 0 ]]
grep -Fq "podsd.service comes from $home_unit, so setup-user leaves it alone" "$fixture/result.log"
second_run_changes_nothing

printf '%s\n' 'Case: a setup marker folder that cannot be written'
new_home markers-read-only
mkdir -p -- "$plugin_link" "${setup_done%/*}"
chmod 0555 -- "${setup_done%/*}"
show_state before
if run_setup; then status=0; else status=1; fi
chmod 0755 -- "${setup_done%/*}"
show_state after
[[ $status == 1 ]]
# The run stops at the marker check, not at some earlier write into the folder.
grep -Fq "cannot update the setup markers: $XDG_CONFIG_HOME/pods/package-enable.owed" "$fixture/result.log"
[[ $(calls 'systemctl --user enable podsd.service') == 0 && ! -e $units/podsd.service.enabled ]]

printf '%s\n' 'Case: both setup markers left behind in a folder that cannot be written'
new_home markers-owed-read-only
mkdir -p -- "$plugin_link" "${setup_done%/*}"
touch -- "$setup_done" "$XDG_CONFIG_HOME/pods/package-enable.owed"
chmod 0555 -- "${setup_done%/*}"
show_state before
if run_setup; then status=0; else status=1; fi
chmod 0755 -- "${setup_done%/*}"
show_state after
[[ $status == 1 ]]
grep -Fq "cannot update the setup markers: $XDG_CONFIG_HOME/pods/package-enable.owed" "$fixture/result.log"
[[ $(calls 'systemctl --user enable podsd.service') == 0 && ! -e $units/podsd.service.enabled ]]

printf '%s\n' 'Case: an enabled web installer copy and an owed marker in a folder that cannot be written'
new_home web-owed-read-only
mkdir -p -- "${home_unit%/*}" "${setup_done%/*}" "$units"
cp -- "$web_unit" "$home_unit"
touch -- "$XDG_CONFIG_HOME/pods/package-enable.owed" "$units/podsd.service.enabled" "$units/podsd.service.active"
chmod 0555 -- "${setup_done%/*}"
show_state before
if run_setup; then status=0; else status=1; fi
chmod 0755 -- "${setup_done%/*}"
show_state after
[[ $status == 1 ]]
grep -Fq "cannot update the setup markers: $XDG_CONFIG_HOME/pods/package-enable.owed" "$fixture/result.log"
[[ $(calls 'systemctl --user disable --now podsd.service') == 0 ]]
cmp -- "$web_unit" "$home_unit"
[[ -f $units/podsd.service.enabled && -f $units/podsd.service.active ]]

printf '%s\n' 'Case: a widget marker that cannot be removed'
new_home pending-read-only
mkdir -p -- "${plugin_link%/*}" "${pending%/*}"
ln -s -- "$packaged_plugin" "$plugin_link"
touch -- "$pending" "$setup_done"
chmod 0555 -- "${pending%/*}"
show_state before
if run_setup; then status=0; else status=1; fi
chmod 0755 -- "${pending%/*}"
show_state after
[[ $status == 1 ]]
grep -Fq "cannot update the widget marker: $pending" "$fixture/result.log"
[[ -f $pending && $(calls 'omarchy-shell shell putBarWidget superwhisper.pods {}') == 0 ]]

printf '%s\n' 'Case: a first run stopped after the setup markers and before the enable'
new_home enable-stopped
mkdir -p -- "$omarchy_dir" "${setup_done%/*}"
touch -- "$setup_done" "$XDG_CONFIG_HOME/pods/package-enable.owed"
show_state before
run_setup
show_state after
[[ -f $setup_done && ! -e $XDG_CONFIG_HOME/pods/package-enable.owed && -f $units/podsd.service.enabled ]]
[[ $(calls 'systemctl --user enable podsd.service') == 1 ]]
second_run_changes_nothing

for name in XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME; do
    printf 'Case: %s resolves to /\n' "$name"
    new_home "root-$name"
    export "$name=/.."
    # A run that gets past the missing guard stops at the lock, before it writes anything.
    export PODS_TEST_LOCK_FAIL=1
    show_state before
    if run_setup; then status=0; else status=1; fi
    show_state after
    [[ $status == 1 ]]
    grep -Fq 'XDG directories must not resolve to /' "$fixture/result.log"
    [[ ! -s $TEST_COMMANDS ]]
done

printf '%s\n' 'Case: a pods-ctl link the user made, with no pods beside it'
new_home own-ctl
mkdir -p -- "$HOME/.local/bin"
ln -s -- pods "$HOME/.local/bin/pods-ctl"
show_state before
run_setup
show_state after
[[ $(readlink -- "$HOME/.local/bin/pods-ctl") == pods ]]
second_run_changes_nothing

printf '%s\n' 'Case: the user disables the daemon after setup, then logs in again'
new_home disabled
mkdir -p -- "$omarchy_dir"
run_setup
systemctl --user disable --now podsd.service
: > "$TEST_COMMANDS"
run_setup
[[ ! -f $units/podsd.service.enabled && ! -f $units/podsd.service.active ]]
[[ $(calls 'systemctl --user enable podsd.service') == 0 && $(calls 'systemctl --user start podsd.service') == 0 ]]
grep -Fq 'podsd.service is disabled, so setup-user leaves it stopped' "$fixture/result.log"

printf '%s\n' 'Case: the web installer runs again after the package set the user up'
new_home web-again
mkdir -p -- "$omarchy_dir"
run_setup
mkdir -p -- "${home_unit%/*}"
cp -- "$web_unit" "$home_unit"
touch -- "$units/podsd.service.enabled"
show_state before
: > "$TEST_COMMANDS"
run_setup
show_state after
[[ ! -e $home_unit && -f $units/podsd.service.enabled && -f $units/podsd.service.active ]]
[[ $(calls 'systemctl --user enable podsd.service') == 1 && $(calls 'systemctl --user restart podsd.service') == 1 ]]
second_run_changes_nothing

printf '%s\n' 'Case: a first run stopped after it moved a disabled web installer copy aside'
new_home web-disabled-stopped
mkdir -p -- "${home_unit%/*}"
cp -- "$web_unit" "$home_unit"
export PODS_TEST_RELOAD_FAIL=1
show_state before
if run_setup; then exit 1; fi
show_state 'after, stopped'
[[ ! -e $home_unit ]]
unset PODS_TEST_RELOAD_FAIL
run_setup
show_state 'after, run again'
[[ ! -f $units/podsd.service.enabled && ! -f $units/podsd.service.active ]]
[[ $(calls 'systemctl --user enable podsd.service') == 0 ]]
second_run_changes_nothing

printf '%s\n' 'Case: a first run stopped after it disabled an enabled web installer copy'
new_home web-enabled-stopped
mkdir -p -- "${home_unit%/*}" "$units"
cp -- "$web_unit" "$home_unit"
touch -- "$units/podsd.service.enabled" "$units/podsd.service.active"
export PODS_TEST_STOP_FAIL=1
show_state before
if run_setup; then exit 1; fi
show_state 'after, stopped'
[[ -f $home_unit && ! -f $units/podsd.service.enabled ]]
unset PODS_TEST_STOP_FAIL
run_setup
show_state 'after, run again'
[[ ! -e $home_unit && -f $units/podsd.service.enabled && -f $units/podsd.service.active ]]
[[ $(calls 'systemctl --user enable podsd.service') == 1 ]]
second_run_changes_nothing

printf '%s\n' 'Case: XDG folders outside the defaults and web installer copies in two unit folders'
new_home xdg
export XDG_CONFIG_HOME="$HOME/config" XDG_DATA_HOME="$HOME/data"
pending="$XDG_CONFIG_HOME/pods/omarchy-widget.pending"
setup_done="$XDG_CONFIG_HOME/pods/package-setup.done"
config_unit="$XDG_CONFIG_HOME/systemd/user/podsd.service"
default_data_unit="$HOME/.local/share/systemd/user/podsd.service"
mkdir -p -- "$omarchy_dir" "${config_unit%/*}" "${default_data_unit%/*}" "$units"
cp -- "$web_unit" "$config_unit"
cp -- "$web_unit" "$default_data_unit"
touch -- "$units/podsd.service.enabled" "$units/podsd.service.active"
show_state before
run_setup
show_state after
[[ ! -e $config_unit && ! -e $default_data_unit && ! -e $XDG_CONFIG_HOME/omarchy ]]
[[ -f $(printf '%s\n' "$config_unit".before-package.*) && -f $(printf '%s\n' "$default_data_unit".before-package.*) ]]
# The stub names the config copy as the fragment, so only that copy is disabled.
[[ $(calls 'systemctl --user disable --now podsd.service') == 1 ]]
[[ -f $setup_done && -f $units/podsd.service.enabled && -f $units/podsd.service.active ]]
[[ $(readlink -- "$plugin_link") == "$packaged_plugin" && ! -e $pending ]]
second_run_changes_nothing

printf '%s\n' 'Case: the C++ daemon settings beside a pods folder that already exists'
new_home collision
mkdir -p -- "$XDG_CONFIG_HOME/librepods" "$XDG_CONFIG_HOME/pods"
printf 'old prefs\n' > "$XDG_CONFIG_HOME/librepods/prefs.json"
printf 'new prefs\n' > "$XDG_CONFIG_HOME/pods/prefs.json"
show_state before
run_setup
show_state after
[[ $(< "$XDG_CONFIG_HOME/librepods/prefs.json") == 'old prefs' && $(< "$XDG_CONFIG_HOME/pods/prefs.json") == 'new prefs' ]]
grep -Fq "leaving $XDG_CONFIG_HOME/librepods, because $XDG_CONFIG_HOME/pods already exists" "$fixture/result.log"
second_run_changes_nothing

printf '%s\n' 'Case: a podsd.service the user masked before the first run'
new_home masked
mkdir -p -- "${home_unit%/*}" "$units" "$omarchy_dir"
ln -s -- /dev/null "$home_unit"
touch -- "$units/podsd.service.masked"
show_state before
run_setup
show_state after
[[ -L $home_unit && -f $setup_done && ! -f $units/podsd.service.enabled && ! -f $units/podsd.service.active ]]
[[ $(calls 'systemctl --user enable podsd.service') == 0 ]]
grep -Fq 'podsd.service is masked, so setup-user leaves it alone' "$fixture/result.log"
second_run_changes_nothing

printf '%s\n' 'Case: a podsd.service the user masked for this boot only'
new_home masked-runtime
runtime_mask="$XDG_RUNTIME_DIR/systemd/user/podsd.service"
mkdir -p -- "${runtime_mask%/*}" "$units" "$omarchy_dir"
ln -s -- /dev/null "$runtime_mask"
touch -- "$units/podsd.service.masked-runtime"
show_state before
run_setup
show_state after
[[ -L $runtime_mask && -f $units/podsd.service.masked-runtime && ! -f $units/podsd.service.active ]]
[[ $(calls 'systemctl --user enable podsd.service') == 0 && $(calls 'systemctl --user start podsd.service') == 0 ]]
grep -Fq 'podsd.service is masked, so setup-user leaves it alone' "$fixture/result.log"
second_run_changes_nothing

printf '%s\n' 'Case: the removal notes let a later install enable the daemon again'
removal_notes="$root/packaging/omarchy/pods/README.md"
# corner: the notes act on links that dangle, so a machine with the pods package installed skips both cases.
if [[ -e /usr/lib/systemd/user/podsd.service || -e $packaged_plugin ]]; then
    printf '%s\n' 'skipped: the pods package is installed here, so its links do not dangle'
else
    new_home removal
    unit_link="$XDG_CONFIG_HOME/systemd/user/graphical-session.target.wants/podsd.service"
    # Sample input: the fenced block of the notes, from its plugin_link= line to the closing fence.
    sed -n '/^plugin_link=/,/^```$/p' "$removal_notes" | sed '$d' > "$case_dir/removal.sh"
    # shellcheck disable=SC2016
    grep -Fq 'unlink -- "$unit_link"' "$case_dir/removal.sh"
    mkdir -p -- "$omarchy_dir" "${unit_link%/*}"
    run_setup
    [[ -f $setup_done && -f $units/podsd.service.enabled && -L $plugin_link ]]
    # The stub keeps the enabled state in its own folder, so the link a real enable makes is made here.
    "$real_ln" -s -- /usr/lib/systemd/user/podsd.service "$unit_link"
    show_state 'installed, then the package dropped'
    bash "$case_dir/removal.sh"
    # A removed enable link reads as disabled once the package is back.
    rm -f -- "$units/podsd.service.enabled" "$units/podsd.service.active"
    show_state 'after the removal notes'
    [[ ! -L $unit_link && ! -L $plugin_link && ! -e $setup_done ]]
    : > "$TEST_COMMANDS"
    run_setup
    show_state 'installed again'
    [[ -f $setup_done && -f $units/podsd.service.enabled && -f $units/podsd.service.active ]]
    [[ $(calls 'systemctl --user enable podsd.service') == 1 && $(readlink -- "$plugin_link") == "$packaged_plugin" ]]

    printf '%s\n' 'Case: the removal notes keep a daemon the user disabled disabled'
    new_home removal-disabled
    mkdir -p -- "$omarchy_dir"
    run_setup
    # The user disables the daemon, so no enable link is left for the notes to find.
    rm -f -- "$units/podsd.service.enabled" "$units/podsd.service.active"
    bash "$fixture/removal/removal.sh"
    [[ -f $setup_done && ! -L $plugin_link ]]
    : > "$TEST_COMMANDS"
    run_setup
    [[ ! -f $units/podsd.service.enabled && $(calls 'systemctl --user enable podsd.service') == 0 ]]
    grep -Fq 'podsd.service is disabled, so setup-user leaves it stopped' "$fixture/result.log"
fi

printf '%s\n' 'Case: BlueZ does not answer'
new_home no-bluez
export PODS_TEST_NO_BLUEZ=1
run_setup
grep -Fq 'Pods could not ask BlueZ about hci0' "$fixture/result.log"
if grep -Fq 'BlueZ experimental monitoring' "$fixture/result.log"; then exit 1; fi

printf '%s\n' 'Case: real busctl against a BlueZ that never answers and one only a service file would start'
bluez_bus_can_run
new_home bluez-stall
bluez_bus_case silent "$setup_user"
new_home bluez-activation
bluez_bus_case activatable "$setup_user"

printf '%s\n' 'Case: run as root'
new_home root
export PODS_TEST_ROOT=1
if run_setup; then exit 1; fi
grep -Fq 'run as your own user' "$fixture/result.log"
[[ -z $(listing) && ! -s $TEST_COMMANDS ]]

printf '%s\n' 'Case: the runtime directory lock fails'
new_home lock
export PODS_TEST_LOCK_FAIL=1
if run_setup; then exit 1; fi
grep -Fq "could not lock runtime directory: $XDG_RUNTIME_DIR" "$fixture/result.log"
[[ -z $(listing) && ! -s $TEST_COMMANDS ]]
printf '%s\n' 'Setup-user tests passed'
