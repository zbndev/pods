#!/usr/bin/env bash
# Uninstall and systemd unit ownership cases; sourced by tests/packaging.sh.
[[ -f ${fixture:-}/.pods-packaging-fixture ]] || { printf '%s: run tests/packaging.sh, which makes the fixture this part writes into\n' "${BASH_SOURCE[0]}" >&2; exit 1; }

printf '%s\n' 'Testing that uninstall leaves a separately managed daemon alone'
printf '[Service]\nExecStart=/usr/bin/true\n' > "$fixture/separately-managed.service"
ln -s -- "$fixture/separately-managed.service" "$unit"
# An install would replace the other tool's unit link with a plain file.
home_before=$(home_snapshot)
commands_before=$(wc -l < "$TEST_COMMANDS")
expect_error "another tool manages podsd.service at $unit" env PODS_SKIP_PACKAGES=0 "$install" --binary "$fixture/pods-good"
[[ $(home_snapshot) == "$home_before" && -L $unit && $(wc -l < "$TEST_COMMANDS") == "$commands_before" ]]
touch "$XDG_RUNTIME_DIR/pods.sock"
before=$(grep -c '^systemctl ' "$TEST_COMMANDS")
"$uninstall" --keep-keys > result.log 2>&1
[[ -L $unit && -e $XDG_RUNTIME_DIR/pods.sock ]]
[[ $(grep -c '^systemctl ' "$TEST_COMMANDS") == "$before" ]]
grep -Fq "leaving linked unit $unit alone" result.log
# A purge would delete the pairing data the other tool's daemon still uses.
mkdir -p -- "$XDG_STATE_HOME/pods"
printf 'keys\n' > "$XDG_STATE_HOME/pods/keys.json"
home_before=$(home_snapshot)
commands_before=$(wc -l < "$TEST_COMMANDS")
expect_error "refusing to purge Pods data while another tool manages podsd.service at $unit" "$uninstall" --purge
[[ $(home_snapshot) == "$home_before" && $(wc -l < "$TEST_COMMANDS") == "$commands_before" ]]
remove_fixture_tree "$XDG_STATE_HOME/pods"
remove_fixture_file "$unit"
remove_fixture_file "$XDG_RUNTIME_DIR/pods.sock"

printf '%s\n' 'Testing that uninstall stops its own daemon beside a linked lower priority unit'
"$install" --binary "$fixture/pods-good"
mkdir -p -- "${shadow%/*}"
ln -s -- "$fixture/separately-managed.service" "$shadow"
home_before=$(home_snapshot)
commands_before=$(wc -l < "$TEST_COMMANDS")
# An install would delete the other tool's lower priority unit link.
expect_error "another tool manages podsd.service at $shadow" env PODS_SKIP_PACKAGES=0 "$install" --binary "$fixture/pods-good"
[[ $(home_snapshot) == "$home_before" && -L $shadow && $(wc -l < "$TEST_COMMANDS") == "$commands_before" ]]
expect_error "refusing to purge Pods data while another tool manages podsd.service at $shadow" "$uninstall" --purge
[[ $(home_snapshot) == "$home_before" && $(wc -l < "$TEST_COMMANDS") == "$commands_before" ]]
touch "$XDG_RUNTIME_DIR/pods.sock"
run_start=$(wc -l < "$TEST_COMMANDS")
"$uninstall" > result.log 2>&1
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
grep -Fqx 'systemctl --user disable --now podsd.service' <<< "$run_commands"
grep -Fq "leaving linked unit $shadow alone" result.log
[[ ! -e $unit && ! -e $XDG_RUNTIME_DIR/pods.sock && ! -f $XDG_RUNTIME_DIR/podsd.service.enabled ]]
[[ -L $shadow && -f $fixture/separately-managed.service ]]
remove_fixture_file "$shadow"

printf '%s\n' 'Testing that uninstall leaves a daemon from a higher priority unit running'
foreign="$XDG_RUNTIME_DIR/systemd/user/podsd.service"
mkdir -p -- "${foreign%/*}" "${shadow%/*}"
printf '[Service]\nExecStart=/usr/bin/true\n' > "$foreign"
cp -- "$root/packaging/systemd/podsd.service" "$shadow"
touch "$XDG_RUNTIME_DIR/podsd.service.enabled" "$XDG_RUNTIME_DIR/podsd.service.active" "$XDG_RUNTIME_DIR/pods.sock"
# A purge would delete the pairing data under the daemon that keeps running.
mkdir -p -- "$XDG_STATE_HOME/pods"
printf 'keys\n' > "$XDG_STATE_HOME/pods/keys.json"
run_start=$(wc -l < "$TEST_COMMANDS")
expect_error "refusing to purge Pods data while podsd.service runs from $foreign, which is not the unit the installer writes" "$uninstall" --purge
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
if grep -Eq '^systemctl --user (disable|stop) ' <<< "$run_commands"; then exit 1; fi
[[ -f $XDG_STATE_HOME/pods/keys.json && -f $shadow && -f $foreign && -f $XDG_RUNTIME_DIR/podsd.service.active ]]
remove_fixture_tree "$XDG_STATE_HOME/pods"
run_start=$(wc -l < "$TEST_COMMANDS")
"$uninstall"
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
if grep -Eq '^systemctl --user (disable|stop) ' <<< "$run_commands"; then exit 1; fi
[[ ! -e $shadow && -f $foreign && -e $XDG_RUNTIME_DIR/pods.sock ]]
[[ -f $XDG_RUNTIME_DIR/podsd.service.enabled && -f $XDG_RUNTIME_DIR/podsd.service.active ]]
for path in "$foreign" "$XDG_RUNTIME_DIR"/{podsd.service.enabled,podsd.service.active,pods.sock}; do
    remove_fixture_file "$path"
done

printf '%s\n' 'Testing that purge stops for a running unit the installer did not write'
# A plain unit at the installer's own path that runs another program is still not the installer's.
mkdir -p -- "${unit%/*}" "$XDG_STATE_HOME/pods"
printf '[Service]\nExecStart=/usr/bin/true\n' > "$unit"
printf 'keys\n' > "$XDG_STATE_HOME/pods/keys.json"
touch "$XDG_RUNTIME_DIR/podsd.service.enabled" "$XDG_RUNTIME_DIR/podsd.service.active"
home_before=$(home_snapshot)
run_start=$(wc -l < "$TEST_COMMANDS")
expect_error "refusing to purge Pods data while podsd.service runs from $unit, which is not the unit the installer writes" "$uninstall" --purge
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
if grep -Eq '^systemctl --user (disable|stop) ' <<< "$run_commands"; then exit 1; fi
[[ $(home_snapshot) == "$home_before" && -f $XDG_RUNTIME_DIR/podsd.service.active ]]
for path in "$unit" "$XDG_RUNTIME_DIR"/{podsd.service.enabled,podsd.service.active}; do
    remove_fixture_file "$path"
done
# The installer's own unit, running, still purges.
"$install" --binary "$fixture/pods-good"
[[ -f $XDG_RUNTIME_DIR/podsd.service.active ]]
"$uninstall" --purge
[[ ! -e $XDG_STATE_HOME/pods && ! -e $unit && ! -f $XDG_RUNTIME_DIR/podsd.service.active ]]

printf '%s\n' 'Testing that uninstall leaves a plain unit the installer did not write'
foreign_unit=$'[Service]\nExecStart=/usr/bin/pods daemon'
"$install" --binary "$fixture/pods-good"
printf '%s\n' "$foreign_unit" > "$unit"
touch "$XDG_RUNTIME_DIR/pods.sock"
run_start=$(wc -l < "$TEST_COMMANDS")
"$uninstall" > result.log 2>&1
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
if grep -Eq '^systemctl --user (disable|stop) ' <<< "$run_commands"; then exit 1; fi
[[ -f $unit && ! -L $unit ]]
printf '%s\n' "$foreign_unit" | cmp -- - "$unit"
[[ -f $XDG_RUNTIME_DIR/podsd.service.enabled && -f $XDG_RUNTIME_DIR/podsd.service.active && -e $XDG_RUNTIME_DIR/pods.sock ]]
[[ ! -e $app ]]
grep -Fq "leaving $unit alone, as the installer did not write it" result.log
remove_fixture_file "$unit"
# A foreign unit at the primary path hides the installer's shadow copy, so only the shadow goes.
"$install" --binary "$fixture/pods-good"
mkdir -p -- "${shadow%/*}"
cp -- "$root/packaging/systemd/podsd.service" "$shadow"
printf '%s\n' "$foreign_unit" > "$unit"
run_start=$(wc -l < "$TEST_COMMANDS")
"$uninstall" > result.log 2>&1
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
if grep -Eq '^systemctl --user (disable|stop) ' <<< "$run_commands"; then exit 1; fi
[[ ! -e $shadow && -f $unit && ! -L $unit ]]
printf '%s\n' "$foreign_unit" | cmp -- - "$unit"
[[ -f $XDG_RUNTIME_DIR/podsd.service.enabled && -f $XDG_RUNTIME_DIR/podsd.service.active && -e $XDG_RUNTIME_DIR/pods.sock ]]
grep -Fq "leaving $unit alone, as the installer did not write it" result.log
# A stopped custom daemon lets --purge clear the data while leaving the foreign unit in place.
remove_fixture_file "$XDG_RUNTIME_DIR/podsd.service.active"
mkdir -p -- "$XDG_STATE_HOME/pods"
printf 'keys\n' > "$XDG_STATE_HOME/pods/keys.json"
run_start=$(wc -l < "$TEST_COMMANDS")
"$uninstall" --purge > result.log 2>&1
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
if grep -Eq '^systemctl --user (disable|stop) ' <<< "$run_commands"; then exit 1; fi
[[ -f $unit && ! -L $unit && ! -e $XDG_STATE_HOME/pods ]]
printf '%s\n' "$foreign_unit" | cmp -- - "$unit"
grep -Fq "leaving $unit alone, as the installer did not write it" result.log
for path in "$unit" "$XDG_RUNTIME_DIR"/{podsd.service.enabled,pods.sock}; do
    remove_fixture_file "$path"
done

printf '%s\n' 'Testing that install refuses a plain unit the installer did not write'
mkdir -p -- "${unit%/*}" "${shadow%/*}"
printf '%s\n' "$foreign_unit" > "$unit"
home_before=$(home_snapshot)
commands_before=$(wc -l < "$TEST_COMMANDS")
expect_error "podsd.service at $unit is not the unit the installer writes. Move it aside before installing" \
    env PODS_SKIP_PACKAGES=0 "$install" --binary "$fixture/pods-good"
[[ $(home_snapshot) == "$home_before" && $(wc -l < "$TEST_COMMANDS") == "$commands_before" ]]
remove_fixture_file "$unit"
printf '%s\n' "$foreign_unit" > "$shadow"
home_before=$(home_snapshot)
commands_before=$(wc -l < "$TEST_COMMANDS")
expect_error "podsd.service at $shadow is not the unit the installer writes. Move it aside before installing" \
    env PODS_SKIP_PACKAGES=0 "$install" --binary "$fixture/pods-good"
[[ $(home_snapshot) == "$home_before" && $(wc -l < "$TEST_COMMANDS") == "$commands_before" ]]
remove_fixture_file "$shadow"

printf '%s\n' 'Testing that uninstall removes the socket only after it stopped its own daemon'
PODS_SKIP_SERVICE=1 "$install" --binary "$fixture/pods-good"
touch "$XDG_RUNTIME_DIR/pods.sock"
PODS_SKIP_SERVICE=1 "$uninstall"
[[ ! -e $unit && -e $XDG_RUNTIME_DIR/pods.sock ]]
# Our own unit with no running daemon is disabled, and the socket it never held stays.
"$install" --binary "$fixture/pods-good"
remove_fixture_file "$XDG_RUNTIME_DIR/podsd.service.active"
run_start=$(wc -l < "$TEST_COMMANDS")
"$uninstall"
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
grep -Fqx 'systemctl --user disable --now podsd.service' <<< "$run_commands"
[[ ! -e $unit && ! -f $XDG_RUNTIME_DIR/podsd.service.enabled && -e $XDG_RUNTIME_DIR/pods.sock ]]
remove_fixture_file "$XDG_RUNTIME_DIR/pods.sock"

printf '%s\n' 'Testing that uninstall removes the units setup-user moved aside'
"$install" --binary "$fixture/pods-good"
retired='before-package.1764500000123456789'
mkdir -p -- "${shadow%/*}" "${default_shadow%/*}"
cp -- "$root/packaging/systemd/podsd.service" "$unit.$retired"
cp -- "$root/packaging/systemd/podsd.service" "$default_shadow.$retired"
# setup-user writes none of these: a nearby name, an edited unit and a link.
cp -- "$root/packaging/systemd/podsd.service" "$unit.$retired.bak"
cp -- "$root/packaging/systemd/podsd.service" "$unit.before-package."
printf '[Service]\nExecStart=/opt/pods/pods daemon\n' > "$shadow.$retired"
ln -s -- "$unit.$retired.bak" "$default_shadow.before-package.1764500000123456790"
"$uninstall"
[[ ! -e $unit && ! -e $unit.$retired && ! -e $default_shadow.$retired ]]
[[ -f $unit.$retired.bak && -f $unit.before-package. && -f $shadow.$retired ]]
[[ -L $default_shadow.before-package.1764500000123456790 ]]
for path in "$unit".before-package.* "$shadow.$retired" "$default_shadow".before-package.*; do
    remove_fixture_file "$path"
done
