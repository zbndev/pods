#!/usr/bin/env bash
# Failed install rollback, interrupt, SIGPIPE, hint, and dependency cases; sourced by tests/packaging.sh.
[[ -f ${fixture:-}/.pods-packaging-fixture ]] || { printf '%s: run tests/packaging.sh, which makes the fixture this part writes into\n' "${BASH_SOURCE[0]}" >&2; exit 1; }

printf '%s\n' 'Testing that a failed install puts the legacy widget back'
real_mv=$(command -v mv)
mkdir -- fail-mv
cat > fail-mv/mv <<STUB
#!/bin/sh
# Fails the one move whose destination matches PODS_TEST_FAIL_MV and runs every other move.
for destination; do :; done
case \$destination in \$PODS_TEST_FAIL_MV) exit 1 ;; esac
exec $real_mv "\$@"
STUB
chmod 0755 -- fail-mv/mv
legacy_widget="$plugin/io.github.thisisgm.omapods"
"$install" --binary "$fixture/pods-good"
mkdir -- "$legacy_widget"
printf 'legacy plugin\n' > "$legacy_widget/manifest.json"
# An upgrade whose previous link cannot be published fails before the legacy widget is touched.
run_start=$(wc -l < "$TEST_COMMANDS")
expect_error "rolling back $upgrade" env PATH="$fixture/fail-mv:$PATH" PODS_TEST_FAIL_MV="$app/previous" "$good/install.sh"
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
[[ $(readlink -- "$app/current") == "$version" && ! -e $app/$upgrade && ! -L $app/previous ]]
grep -Fqx 'legacy plugin' "$legacy_widget/manifest.json"
if grep -Fq 'omarchy plugin disable io.github.thisisgm.omapods' <<< "$run_commands"; then exit 1; fi
# A legacy widget that was disabled but could not be moved aside.
run_start=$(wc -l < "$TEST_COMMANDS")
expect_error "rolling back $version" env PATH="$fixture/fail-mv:$PATH" \
    PODS_TEST_FAIL_MV="$HOME/.config/omarchy/pods-legacy.*/io.github.thisisgm.omapods" "$install" --binary "$fixture/pods-good"
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
[[ $(readlink -- "$app/current") == "$version" ]]
grep -Fqx 'legacy plugin' "$legacy_widget/manifest.json"
grep -Fqx 'omarchy plugin disable io.github.thisisgm.omapods' <<< "$run_commands"
grep -Fqx 'omarchy plugin enable io.github.thisisgm.omapods' <<< "$run_commands"
grep -Fq 'legacy widget io.github.thisisgm.omapods is back at its default place in the bar' result.log
"$uninstall"
remove_fixture_tree "$legacy_widget"

printf '%s\n' 'Testing that an interrupt during the widget wait puts the legacy widget back'
cp -- stubs/omarchy stubs/omarchy.orig
cat > stubs/omarchy <<'STUB'
#!/bin/sh
printf 'omarchy %s\n' "$*" >> "$TEST_COMMANDS"
# Holds one step until the test releases it, as a slow shell would, then answers as the step names.
hold() {
    touch "$XDG_RUNTIME_DIR/held-$1"
    tries=0
    until [ -f "$XDG_RUNTIME_DIR/release-$1" ]; do
        tries=$((tries + 1))
        [ "$tries" -le 100 ] || exit 2
        sleep 0.1
    done
}
case "$1 $2 $3" in
    'plugin enable superwhisper.pods') hold wait; exit 1 ;;
    'plugin disable superwhisper.pods') hold rollback ;;
    'plugin disable io.github.thisisgm.omapods') hold legacy ;;
esac
STUB
chmod 0755 -- stubs/omarchy
# Prints nothing and fails when the stub never reaches the named step.
wait_for_step() {
    local tries
    for ((tries = 0; tries < 100; tries++)); do
        if [[ -f $XDG_RUNTIME_DIR/held-$1 ]]; then return 0; fi
        sleep 0.1
    done
    return 1
}
# The first install of this suite saved its legacy widget in a pods-legacy folder that stays.
saved_widgets=$(compgen -G "$HOME/.config/omarchy/pods-legacy.*")
# An interrupt while the legacy widget is being disabled enables it again and claims no move.
mkdir -- "$legacy_widget"
printf 'legacy plugin\n' > "$legacy_widget/manifest.json"
run_start=$(wc -l < "$TEST_COMMANDS")
"$install" --binary "$fixture/pods-good" > result.log 2>&1 &
installer=$!
wait_for_step legacy
kill -TERM "$installer"
touch "$XDG_RUNTIME_DIR/release-legacy"
interrupt_status=0
wait "$installer" || interrupt_status=$?
[[ $interrupt_status == 143 ]]
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
grep -Fqx 'omarchy plugin enable io.github.thisisgm.omapods' <<< "$run_commands"
if grep -Fq 'is back at its default place' result.log; then exit 1; fi
grep -Fqx 'legacy plugin' "$legacy_widget/manifest.json"
[[ $(compgen -G "$HOME/.config/omarchy/pods-legacy.*") == "$saved_widgets" ]]
[[ ! -e $app/current && ! -e $plugin/superwhisper.pods && ! -e $unit && ! -L $HOME/.local/bin/pods ]]
remove_fixture_tree "$legacy_widget"
# The legacy step stays released, so the runs below pass it at once.
for interrupts in 1 2; do
    mkdir -- "$legacy_widget"
    printf 'legacy plugin\n' > "$legacy_widget/manifest.json"
    "$install" --binary "$fixture/pods-good" > result.log 2>&1 &
    installer=$!
    wait_for_step wait
    kill -TERM "$installer"
    touch "$XDG_RUNTIME_DIR/release-wait"
    wait_for_step rollback
    # The second run also interrupts the rollback while it disables the new widget.
    if ((interrupts == 2)); then kill -TERM "$installer"; fi
    touch "$XDG_RUNTIME_DIR/release-rollback"
    interrupt_status=0
    wait "$installer" || interrupt_status=$?
    [[ $interrupt_status == 143 ]]
    grep -Fqx 'legacy plugin' "$legacy_widget/manifest.json"
    [[ $(compgen -G "$HOME/.config/omarchy/pods-legacy.*") == "$saved_widgets" ]]
    [[ ! -e $app/current && ! -e $plugin/superwhisper.pods && ! -e $unit && ! -L $HOME/.local/bin/pods ]]
    for step in wait rollback; do
        remove_fixture_file "$XDG_RUNTIME_DIR/held-$step"
        remove_fixture_file "$XDG_RUNTIME_DIR/release-$step"
    done
    remove_fixture_tree "$legacy_widget"
done
remove_fixture_file "$XDG_RUNTIME_DIR/held-legacy"
remove_fixture_file "$XDG_RUNTIME_DIR/release-legacy"
mv -f -- stubs/omarchy.orig stubs/omarchy

# A parent may start the installer with SIGPIPE ignored, which Bash then cannot trap, so each case runs both ways.
for disposition in default ignore; do
    printf 'Testing that a failure rolls back after the reader of its messages goes away, SIGPIPE %s\n' "$disposition"
    "$install" --binary "$fixture/pods-good"
    cp -- stubs/omarchy-shell stubs/omarchy-shell.orig
    cat > stubs/omarchy-shell <<'STUB'
#!/bin/sh
printf 'omarchy-shell %s\n' "$*" >> "$TEST_COMMANDS"
printf 'omarchy-shell: no shell is running\n' >&2
# Fails once the stderr reader has gone, so the installer's own failure message meets a closed pipe.
tries=0
until [ -f "$XDG_RUNTIME_DIR/reader-gone" ]; do
    tries=$((tries + 1))
    [ "$tries" -le 100 ] || exit 2
    sleep 0.1
done
exit 1
STUB
    chmod 0755 -- stubs/omarchy-shell
    failure_status=0
    # Only a reader that saw the shell's error closes its end of the pipe and says so.
    env "--$disposition-signal=PIPE" "$good/install.sh" > result.log 2> >(grep -m 1 -q 'no shell is running' && exec 0<&- && touch "$XDG_RUNTIME_DIR/reader-gone") ||
        failure_status=$?
    mv -f -- stubs/omarchy-shell.orig stubs/omarchy-shell
    [[ $(readlink -- "$app/current") == "$version" && ! -e $app/$upgrade && ! -L $app/previous ]]
    [[ $(readlink -- "$HOME/.local/bin/pods") == "$app/current/bin/pods" && -f $unit ]]
    # The failure came before the daemon step, so the old daemon was never stopped.
    [[ -f $XDG_RUNTIME_DIR/podsd.service.active ]]
    # Bash runs the EXIT trap when SIGPIPE ends it and then reports the signal.
    expected_status=141
    # With SIGPIPE ignored the write fails instead, errexit starts the cleanup and the status is 1.
    if [[ $disposition == ignore ]]; then expected_status=1; fi
    [[ $failure_status == "$expected_status" && -f $XDG_RUNTIME_DIR/reader-gone ]]
    remove_fixture_file "$XDG_RUNTIME_DIR/reader-gone"
    "$uninstall"

    printf 'Testing that a rollback finishes after the reader of its messages goes away, SIGPIPE %s\n' "$disposition"
    "$install" --binary "$fixture/pods-good"
    # The upgrade then links the widget itself, so its rollback disables the widget and reports a failure to.
    remove_fixture_file "$plugin/superwhisper.pods"
    cp -- stubs/omarchy stubs/omarchy.orig
    cat > stubs/omarchy <<'STUB'
#!/bin/sh
printf 'omarchy %s\n' "$*" >> "$TEST_COMMANDS"
if [ "$1 $2 $3" = 'plugin disable superwhisper.pods' ]; then
    # Fails once the stderr reader has gone, so the rollback's next message meets a closed pipe.
    tries=0
    until [ -f "$XDG_RUNTIME_DIR/reader-gone" ]; do
        tries=$((tries + 1))
        [ "$tries" -le 100 ] || exit 2
        sleep 0.1
    done
    exit 1
fi
STUB
    chmod 0755 -- stubs/omarchy
    rollback_status=0
    # Only a reader that saw the rollback's first line closes its end of the pipe and says so.
    env "--$disposition-signal=PIPE" "$failed/install.sh" > result.log 2> >(grep -m 1 -q "rolling back $upgrade" && exec 0<&- && touch "$XDG_RUNTIME_DIR/reader-gone") ||
        rollback_status=$?
    mv -f -- stubs/omarchy.orig stubs/omarchy
    [[ $(readlink -- "$app/current") == "$version" && ! -e $app/$upgrade && ! -e $plugin/superwhisper.pods ]]
    # The old daemon was running, so the rollback's last step restarted it on the old version.
    [[ $(tail -n 1 "$TEST_COMMANDS") == "$version" && -f $XDG_RUNTIME_DIR/podsd.service.active ]]
    [[ $rollback_status == 1 && -f $XDG_RUNTIME_DIR/reader-gone ]]
    remove_fixture_file "$XDG_RUNTIME_DIR/reader-gone"
    "$uninstall"

    printf 'Testing that a second interrupt does not end a restore step of the rollback, SIGPIPE %s\n' "$disposition"
    "$install" --binary "$fixture/pods-good"
    cp -- stubs/systemctl stubs/systemctl.orig
    cat > stubs/systemctl <<STUB
#!/bin/sh
# The rollback's restart of the old daemon gets TERM, standing in for the INT a second Ctrl-C sends to the whole group.
if [ "\$*" = '--user restart podsd.service' ] && [ "\$(readlink "\$XDG_DATA_HOME/pods/app/current")" = $version ]; then
    kill -TERM \$\$
    touch "\$XDG_RUNTIME_DIR/restart-survived"
fi
exec "$fixture/stubs/systemctl.orig" "\$@"
STUB
    chmod 0755 -- stubs/systemctl
    rollback_status=0
    env "--$disposition-signal=PIPE" "$failed/install.sh" > result.log 2>&1 || rollback_status=$?
    mv -f -- stubs/systemctl.orig stubs/systemctl
    grep -Fq 'failed health check' result.log
    [[ $rollback_status == 1 && -f $XDG_RUNTIME_DIR/restart-survived ]]
    # The restart ran to its end, so the old daemon is running again on the old version.
    [[ $(tail -n 1 "$TEST_COMMANDS") == "$version" && -f $XDG_RUNTIME_DIR/podsd.service.active ]]
    [[ $(readlink -- "$app/current") == "$version" && ! -e $app/$upgrade ]]
    remove_fixture_file "$XDG_RUNTIME_DIR/restart-survived"
    "$uninstall"
done

printf '%s\n' 'Testing the BlueZ hint when BlueZ does not answer'
PODS_TEST_NO_BLUEZ=1 "$install" --binary "$fixture/pods-good" > result.log 2>&1
if grep -Fq 'BlueZ experimental monitoring is off' result.log; then exit 1; fi
grep -Fq 'Pods could not ask BlueZ about hci0' result.log
grep -Fq 'run omarchy pkg add pods or rerun the unpinned web installer' result.log
"$uninstall"

printf '%s\n' 'Testing the BlueZ probes with real busctl against a BlueZ that never answers'
# A distribution container may lack a program this case needs or a passwd entry for its uid, so only there it may skip.
if ((distro_check)) && ! bluez_bus_can_run; then
    printf '%s\n' 'Skipped: this container cannot run the real busctl case'
else
    bluez_bus_can_run
    bluez_bus_case silent "$install" --binary "$fixture/pods-good"
    "$uninstall"
    bluez_bus_case activatable "$install" --binary "$fixture/pods-good"
    "$uninstall"
fi

printf '%s\n' 'Testing that the librepods binary goes only when its unit runs it from the home'
legacy_unit="$XDG_CONFIG_HOME/systemd/user/librepods.service"
mkdir -p -- "${legacy_unit%/*}"
printf '[Service]\n#ExecStart=%%h/.local/bin/librepods daemon\nExecStart=/usr/bin/librepods\n' > "$legacy_unit"
printf 'other binary\n' > "$HOME/.local/bin/librepods"
"$install" --binary "$fixture/pods-good"
[[ ! -e $legacy_unit && $(< "$HOME/.local/bin/librepods") == 'other binary' ]]
"$uninstall"
remove_fixture_file "$HOME/.local/bin/librepods"
# A local bin folder linked out of the home holds nothing the installer may delete.
mv -T -- "$HOME/.local/bin" "$fixture/bin-aside"
mkdir -- "$fixture/outside-bin"
ln -s -- "$fixture/outside-bin" "$HOME/.local/bin"
printf '[Service]\nExecStart=%%h/.local/bin/librepods daemon\n' > "$legacy_unit"
printf 'old binary\n' > "$fixture/outside-bin/librepods"
ln -s -- librepods "$fixture/outside-bin/librepods-ctl"
"$install" --binary "$fixture/pods-good"
[[ ! -e $legacy_unit && $(< "$fixture/outside-bin/librepods") == 'old binary' ]]
[[ $(readlink -- "$fixture/outside-bin/librepods-ctl") == librepods ]]
"$uninstall"
remove_fixture_file "$fixture/outside-bin/librepods-ctl"
remove_fixture_file "$HOME/.local/bin"
mv -T -- "$fixture/bin-aside" "$HOME/.local/bin"

printf '%s\n' 'Testing that only Omarchy hears about the Omarchy package'
# An omarchy on the host must not answer here, so this run sees every host program except omarchy.
mkdir -- no-omarchy
IFS=: read -ra host_dirs <<< "${PATH#"$fixture/stubs:"}"
for dir in "${host_dirs[@]}"; do
    [[ $dir == /?* ]] || continue
    for program in "$dir"/*; do
        program_name=${program##*/}
        if [[ $program_name != omarchy && -f $program && -x $program && ! -e no-omarchy/$program_name ]]; then
            ln -s -- "$program" "no-omarchy/$program_name"
        fi
    done
done
mv -- stubs/omarchy stubs/omarchy.off
PATH="$fixture/stubs:$fixture/no-omarchy" "$install" --binary "$fixture/pods-good" > result.log 2>&1
mv -- stubs/omarchy.off stubs/omarchy
if grep -Fq 'omarchy pkg add pods' result.log; then exit 1; fi
"$uninstall"

printf '%s\n' 'Testing dependency command selection'
mkdir -p -- managers
export PODS_SKIP_PACKAGES=0
ln -s -- "$(command -v bash)" managers/bash
ln -s -- "$(command -v id)" managers/id
cat > managers/sudo <<'STUB'
#!/bin/sh
printf '%s\n' "sudo $*" >> "$TEST_COMMANDS"
STUB
cat > managers/pacman <<'STUB'
#!/bin/sh
printf '%s\n' "${0##*/} $*" >> "$TEST_COMMANDS"
exit 1
STUB
cp -- managers/pacman managers/rpm
cp -- managers/pacman managers/dpkg-query
cp -- managers/pacman managers/apt-get
cp -- managers/pacman managers/dnf
cp -- managers/pacman managers/zypper
chmod 0755 -- managers/{sudo,pacman,rpm,dpkg-query,apt-get,dnf,zypper}
deps="$root/packaging/dependencies.sh"

expect_package_list() {
    local manager=$1 pulse_package=$2 skip_packages=$3 before
    before=$(wc -l < "$TEST_COMMANDS")
    if ! PODS_SKIP_PACKAGES=$skip_packages PATH="$fixture/managers" "$deps" list > result.log; then
        printf 'dependencies.sh list failed for %s with PODS_SKIP_PACKAGES=%s\n' "$manager" "$skip_packages" >&2
        return 1
    fi
    printf '%s\n' pipewire "$pulse_package" bluez | cmp -- - result.log
    [[ $(wc -l < "$TEST_COMMANDS") == "$before" ]]
}

printf '%s\n' 'Testing dependency lists without running package commands'
expect_package_list pacman pipewire-pulse 0
expect_package_list pacman pipewire-pulse 1
PATH="$fixture/managers" "$deps" install
grep -Fqx 'sudo pacman -S --needed --noconfirm pipewire pipewire-pulse bluez' "$TEST_COMMANDS"
cp -- stubs/omarchy managers/omarchy
PATH="$fixture/managers" "$deps" install
grep -Fqx 'omarchy pkg add pipewire pipewire-pulse bluez' "$TEST_COMMANDS"
rm -- managers/{omarchy,pacman}
expect_package_list apt-get pipewire-pulse 0
PATH="$fixture/managers" "$deps" install
grep -Fqx 'sudo apt-get install -y pipewire pipewire-pulse bluez' "$TEST_COMMANDS"
rm -- managers/apt-get
expect_package_list dnf pipewire-pulseaudio 0
PATH="$fixture/managers" "$deps" install
grep -Fqx 'sudo dnf install -y pipewire pipewire-pulseaudio bluez' "$TEST_COMMANDS"
rm -- managers/dnf
expect_package_list zypper pipewire-pulseaudio 0
PATH="$fixture/managers" "$deps" install
grep -Fqx 'sudo zypper --non-interactive install pipewire pipewire-pulseaudio bluez' "$TEST_COMMANDS"
mkdir -p -- no-managers
ln -s -- "$(command -v bash)" no-managers/bash
ln -s -- "$(command -v id)" no-managers/id
# A glibc distro with none of the four managers needs a way past the package step.
expect_error 'PODS_SKIP_PACKAGES=1' env PATH="$fixture/no-managers" "$deps" install
dependency_status=0
PODS_SKIP_PACKAGES=1 PATH="$fixture/no-managers" "$deps" list > list.log 2> result.log || dependency_status=$?
[[ $dependency_status == 1 && ! -s list.log ]]
grep -Fq 'no supported package manager found' result.log
dependency_status=0
PODS_SKIP_PACKAGES=1 PATH="$fixture/managers" "$deps" invalid > list.log 2> result.log || dependency_status=$?
[[ $dependency_status == 2 && ! -s list.log ]]
grep -Fxq 'Usage: dependencies.sh install|check|list' result.log
