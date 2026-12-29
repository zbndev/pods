#!/usr/bin/env bash
# Web install, Plasma widget, source build, Omarchy handover, and spaced home cases; sourced by tests/packaging.sh.
[[ -f ${fixture:-}/.pods-packaging-fixture ]] || { printf '%s: run tests/packaging.sh, which makes the fixture this part writes into\n' "${BASH_SOURCE[0]}" >&2; exit 1; }

printf '%s\n' 'Testing bundle web install via loopback, checksum refusal, and archive path refusal'
cp -a -- fixture-dist web
python3 - "$fixture/web" "$fixture/port" > server.log 2>&1 <<'PY' &
import functools
import http.server
import pathlib
import sys

handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=sys.argv[1])
with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
    pathlib.Path(sys.argv[2]).write_text(str(server.server_port))
    server.serve_forever()
PY
server=$!
startup_checks=100
for ((i=0; i<startup_checks; i++)); do
    [[ ! -s port ]] || break
    kill -0 "$server"
    sleep 0.1
done
PODS_BASE_URL="http://127.0.0.1:$(< port)"
export PODS_BASE_URL
web_install="$root/packaging/web-install.sh"
sh "$web_install" --version "v$version" --dry-run | grep -Fq "Would download $PODS_BASE_URL/$archive"
expect_error 'PODS_BASE_URL must be a loopback' env PODS_BASE_URL=https://example.test sh "$web_install" --version "$version"
expect_error 'PODS_BASE_URL needs a numeric port' env PODS_BASE_URL='http://127.0.0.1:80@attacker.example:8080' sh "$web_install" --version "$version"
expect_error 'invalid version' sh "$web_install" --version '../bad'
mkdir -p -- redirect-stub
cat > redirect-stub/curl <<'STUB'
#!/bin/sh
set -eu
out=
write_out=0
url=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --output) out=$2; shift ;;
        --write-out) write_out=1; shift ;;
        -q|--globoff|--fail|--silent|--show-error) ;;
        --proto|--tlsv1.2|--max-time) [ "$1" = --tlsv1.2 ] || shift ;;
        *) url=$1 ;;
    esac
    shift
done
if [ "$write_out" -eq 1 ]; then
    case "$url" in
        https://github.com/superultrainc/pods/releases/download/v*/pods-linux-*.sha256)
            printf '%s' "$PODS_STUB_REDIRECT_BASE/sha256"
            ;;
        https://github.com/superultrainc/pods/releases/download/v*/pods-linux-*.tar.zst)
            printf '%s' "$PODS_STUB_REDIRECT_BASE/archive"
            ;;
        *) exit 22 ;;
    esac
else
    case "$url" in
        */sha256) cp -- "$PODS_STUB_SHA" "$out" ;;
        */archive) cp -- "$PODS_STUB_ARCHIVE" "$out" ;;
        *) exit 22 ;;
    esac
fi
STUB
chmod 0755 -- redirect-stub/curl
expect_error 'unexpected asset redirect host' env -u PODS_BASE_URL PATH="$fixture/redirect-stub:$PATH" \
    PODS_STUB_REDIRECT_BASE='https://evil.example/github-production-release-asset/123456' \
    PODS_STUB_ARCHIVE="$fixture/fixture-dist/$archive" PODS_STUB_SHA="$fixture/fixture-dist/$archive.sha256" \
    sh "$web_install" --version "$version"
printf -v redirect_cmd 'sh %q --version %q' "$web_install" "$version"
env -u PODS_BASE_URL PATH="$fixture/redirect-stub:$PATH" \
    PODS_STUB_REDIRECT_BASE='https://release-assets.githubusercontent.com/github-production-release-asset/123456' \
    PODS_STUB_ARCHIVE="$fixture/fixture-dist/$archive" PODS_STUB_SHA="$fixture/fixture-dist/$archive.sha256" \
    script -qe -c "$redirect_cmd" /dev/null < /dev/null
[[ $("$HOME/.local/bin/pods" --version) == "pods $version" ]]
"$root/setup" --uninstall --keep-keys
mkdir -p -- "$plugin/io.github.thisisgm.omapods"
printf 'already disabled\n' > "$plugin/io.github.thisisgm.omapods/manifest.json"
cp -- stubs/omarchy stubs/omarchy.orig
cat > stubs/omarchy <<'STUB'
#!/bin/sh
printf 'omarchy %s\n' "$*" >> "$TEST_COMMANDS"
if [ "$1 $2 $3" = 'plugin disable io.github.thisisgm.omapods' ]; then exit 1; fi
STUB
chmod 0755 -- stubs/omarchy
"$install" --binary "$fixture/pods-good" 2> legacy-disable.log
grep -Fq 'could not disable legacy plugin io.github.thisisgm.omapods' legacy-disable.log
[[ ! -e $plugin/io.github.thisisgm.omapods && -f $plugin/superwhisper.pods/Panel.qml ]]
"$root/setup" --uninstall --keep-keys
mkdir -p -- "$plugin/io.github.thisisgm.omapods"
printf 'keep me on failure\n' > "$plugin/io.github.thisisgm.omapods/manifest.json"
cat > stubs/omarchy <<'STUB'
#!/bin/sh
printf 'omarchy %s\n' "$*" >> "$TEST_COMMANDS"
if [ "$1 $2 $3" = 'plugin enable superwhisper.pods' ]; then exit 1; fi
if [ "$1 $2 $3" = 'plugin disable superwhisper.pods' ] && [ -f "$XDG_RUNTIME_DIR/widget-disable-fails" ]; then exit 1; fi
if [ "$1 $2 $3" = 'plugin enable io.github.thisisgm.omapods' ]; then
    if [ ! -f "$XDG_RUNTIME_DIR/legacy-enable-attempt" ]; then
        touch "$XDG_RUNTIME_DIR/legacy-enable-attempt"
        exit 1
    fi
fi
STUB
chmod 0755 -- stubs/omarchy
run_start=$(wc -l < "$TEST_COMMANDS")
expect_error 'Omarchy could not enable superwhisper.pods' "$install" --binary "$fixture/pods-good"
[[ ! -e $app/current && ! -e $unit && ! -L $HOME/.local/bin/pods ]]
[[ ! -f $XDG_RUNTIME_DIR/podsd.service.active && ! -f $XDG_RUNTIME_DIR/podsd.service.enabled ]]
[[ ! -e $plugin/superwhisper.pods && -f $plugin/io.github.thisisgm.omapods/manifest.json ]]
# The widget steps come before the daemon starts, so a daemon that never ran wrote nothing.
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
if grep -Eq '^systemctl --user (enable|disable|start|restart|stop) podsd\.service$' <<< "$run_commands"; then exit 1; fi
grep -Fqx 'keep me on failure' "$plugin/io.github.thisisgm.omapods/manifest.json"
if grep -Fq 'could not disable widget superwhisper.pods' result.log; then exit 1; fi
grep -Fqx 'omarchy plugin disable superwhisper.pods' <<< "$run_commands"
[[ $(grep -Fxc 'omarchy plugin enable io.github.thisisgm.omapods' "$TEST_COMMANDS") == 2 ]]
remove_fixture_tree "$plugin/io.github.thisisgm.omapods"
# Without a legacy widget, the same failure must still bring back the librepods unit it stopped.
legacy_unit="$(dirname -- "$shadow")/librepods.service"
printf 'ExecStart=%%h/.local/bin/librepods daemon\n' > "$legacy_unit"
printf 'old binary\n' > "$HOME/.local/bin/librepods"
touch "$XDG_RUNTIME_DIR/librepods.service.enabled" "$XDG_RUNTIME_DIR/librepods.service.active"
# A rollback whose widget disable fails says so and still restores everything else.
touch "$XDG_RUNTIME_DIR/widget-disable-fails"
run_start=$(wc -l < "$TEST_COMMANDS")
expect_error 'Omarchy could not enable superwhisper.pods' "$install" --binary "$fixture/pods-good"
grep -Fq 'pods: could not disable widget superwhisper.pods' result.log
remove_fixture_file "$XDG_RUNTIME_DIR/widget-disable-fails"
# This failed install must have stopped librepods itself and then started it again.
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
grep -Fqx 'systemctl --user disable --now librepods.service' <<< "$run_commands"
grep -Fqx 'systemctl --user start librepods.service' <<< "$run_commands"
[[ -f $legacy_unit && -f $HOME/.local/bin/librepods && ! -e $app/current ]]
[[ -f $XDG_RUNTIME_DIR/librepods.service.enabled && -f $XDG_RUNTIME_DIR/librepods.service.active ]]
remove_fixture_file "$legacy_unit"
remove_fixture_file "$HOME/.local/bin/librepods"
remove_fixture_file "$XDG_RUNTIME_DIR/librepods.service.enabled"
remove_fixture_file "$XDG_RUNTIME_DIR/librepods.service.active"
mv -f -- stubs/omarchy.orig stubs/omarchy
"$root/setup" --uninstall --keep-keys
sha_name="$archive.sha256"
printf '%064d  %s\n' 0 "$archive" > "web/$sha_name"
expect_error 'SHA-256 mismatch' sh "$web_install" --version "$version"
mkdir -p -- unsafe
touch unsafe/benign
tar --zstd --transform='s|^benign$|../outside/keys.json|' -cf "web/$archive" -C unsafe benign
(cd -- web && sha256sum -- "$archive" > "$sha_name")
expect_error 'unsafe archive path' sh "$web_install" --version "$version"
rm -- "web/$archive"
ln -s -- ../outside/keys.json unsafe/link
tar --zstd --transform="s|^link$|$name/plugin/Panel.qml|" -cf "web/$archive" -C unsafe link
(cd -- web && sha256sum -- "$archive" > "$sha_name")
expect_error 'unsafe archive entry type' sh "$web_install" --version "$version"
rm -- "web/$archive" unsafe/link
tar --zstd --transform="s|^benign$|$name/plasma-widget/$plasma_id/contents/ui/../../../../outside.qml|" \
    -cf "web/$archive" -C unsafe benign
(cd -- web && sha256sum -- "$archive" > "$sha_name")
expect_error 'unsafe archive path' sh "$web_install" --version "$version"
rm -- "web/$archive"
tar --zstd --transform="s|^benign$|$name/plasma-widget/$plasma_id/contents/extra.sh|" -cf "web/$archive" -C unsafe benign
(cd -- web && sha256sum -- "$archive" > "$sha_name")
expect_error 'unsafe archive path' sh "$web_install" --version "$version"
rm -- "$fixture/web/$archive"
tar --zstd --transform="s|^benign$|$name/licenses/NOTICE|" -cf "web/$archive" -C unsafe benign
(cd -- web && sha256sum -- "$archive" > "$sha_name")
expect_error 'unsafe archive path' sh "$web_install" --version "$version"
rm -- "$fixture/web/$archive"
tar --zstd --transform="s|^benign$|$name/package/extra|" -cf "web/$archive" -C unsafe benign
(cd -- web && sha256sum -- "$archive" > "$sha_name")
expect_error 'unsafe archive path' sh "$web_install" --version "$version"
remove_fixture_file "$fixture/web/$archive"
tar --zstd --transform="s|^benign$|$name/package/.setup-user|" -cf "web/$archive" -C unsafe benign
(cd -- web && sha256sum -- "$archive" > "$sha_name")
expect_error 'unsafe archive path' sh "$web_install" --version "$version"
remove_fixture_file "$fixture/web/$archive"
tar --zstd --transform="s|^benign$|$name/plugin/NOTES.md|" -cf "web/$archive" -C unsafe benign
(cd -- web && sha256sum -- "$archive" > "$sha_name")
expect_error 'unsafe archive path' sh "$web_install" --version "$version"
remove_fixture_file "$fixture/web/$archive"
tampered="$fixture/package-tampered"
mkdir -- "$tampered"
cp -a -- "$bundle" "$tampered/$name"
printf 'tampered\n' >> "$tampered/$name/package/setup-user"
tar --zstd --owner=0 --group=0 --numeric-owner -cf "web/$archive" -C "$tampered" "$name"
(cd -- web && sha256sum -- "$archive" > "$sha_name")
printf -v terminal_cmd 'sh %q --version %q' "$web_install" "$version"
expect_error 'MANIFEST.sha256 does not match the files' script -qe -c "$terminal_cmd" /dev/null < /dev/null
missing="$fixture/licence-missing"
mkdir -- "$missing"
cp -a -- "$bundle" "$missing/$name"
rm -- "$missing/$name/licenses/third-party-licenses.txt"
grep -Fv -- '  licenses/third-party-licenses.txt' "$bundle/MANIFEST.sha256" > "$missing/$name/MANIFEST.sha256"
tar --zstd --owner=0 --group=0 --numeric-owner -cf "web/$archive" -C "$missing" "$name"
(cd -- web && sha256sum -- "$archive" > "$sha_name")
expect_error 'licenses/third-party-licenses.txt' script -qe -c "$terminal_cmd" /dev/null < /dev/null
cp -- "fixture-dist/$archive" "fixture-dist/$sha_name" web/
script -qe -c "$terminal_cmd" /dev/null < /dev/null
[[ $("$HOME/.local/bin/pods" --version) == "pods $version" ]]
cmp -- "$root/LICENSE" "$app/current/licenses/LICENSE"
cmp -- "$root/packaging/third-party-licenses.txt" "$app/current/licenses/third-party-licenses.txt"
cmp -- "$root/packaging/plugin/README.md" "$app/current/plugin/README.md"
[[ ! -e $app/current/README.md ]]
[[ -f outside/keys.json && $(< outside/keys.json) == outside ]]
"$root/setup" --uninstall --keep-keys

printf '%s\n' 'Testing Plasma widget rollback, user installs, and desktops without Plasma'
expect_error 'failed health check' env XDG_CURRENT_DESKTOP=KDE "$failed/install.sh"
[[ ! -L $plasma_link && ! -e $app/current ]]
mkdir -p -- "$plasma_link/contents"
printf 'user widget\n' > "$plasma_link/metadata.json"
XDG_CURRENT_DESKTOP=KDE "$install" --binary "$fixture/pods-good" > result.log 2>&1
grep -Fq "keeping existing Plasma widget at $plasma_link" result.log
"$uninstall"
[[ -d $plasma_link && ! -L $plasma_link && $(< "$plasma_link/metadata.json") == 'user widget' ]]
remove_fixture_tree "$plasma_link"
mv -- stubs/plasmashell stubs/plasmashell.off
"$install" --binary "$fixture/pods-good"
[[ ! -e $plasma_link && ! -L $plasma_link ]]
"$uninstall"
XDG_CURRENT_DESKTOP=KDE "$install" --binary "$fixture/pods-good"
[[ $(readlink -- "$plasma_link") == "$app/current/plasma-widget/$plasma_id" ]]
"$uninstall"
[[ ! -L $plasma_link ]]
mv -- stubs/plasmashell.off stubs/plasmashell

printf '%s\n' 'Testing source build dispatch and non-interactive service mode'
checkout="$fixture/source"
mkdir -p -- "$checkout/crates/daemon"
cp -a -- "$root/packaging" "$root"/{LICENSE,setup,manifest.json,*.qml,*.js,preview.png} "$checkout"
if find "$checkout" -type l | grep -q .; then exit 1; fi
cp -- "$root/crates/daemon/Cargo.toml" "$checkout/crates/daemon"
export PODS_TEST_BINARY="$fixture/pods-good"
cat > stubs/cargo <<'STUB'
#!/bin/sh
set -eu
[ "$*" = "build --release --locked -p pods --target-dir $PWD/target" ] || exit 1
install -Dm755 "$PODS_TEST_BINARY" "$PWD/target/release/pods"
STUB
chmod 0755 -- stubs/cargo
cp -- "$HOME/.bashrc" before.bashrc
calls_before=$(grep -c '^systemctl ' "$TEST_COMMANDS")
INVOCATION_ID=test PODS_SKIP_SERVICE=1 "$checkout/setup" --from-source
cmp -- before.bashrc "$HOME/.bashrc"
[[ $(grep -c '^systemctl ' "$TEST_COMMANDS") == "$calls_before" ]]
PODS_SKIP_SERVICE=1 "$checkout/setup" --uninstall
PODS_SKIP_SERVICE=1 PODS_TEST_GNOME_ENABLE_FAIL=1 XDG_CONFIG_HOME="$XDG_DATA_HOME" \
    "$install" --binary "$fixture/pods-good" > result.log 2>&1
[[ -f $XDG_DATA_HOME/systemd/user/podsd.service && -L $gnome_link ]]
grep -Fq 'log out and back in, then enable' result.log
PODS_SKIP_SERVICE=1 XDG_CONFIG_HOME="$XDG_DATA_HOME" "$uninstall"
[[ ! -e $XDG_DATA_HOME/systemd/user/podsd.service ]]

printf '%s\n' 'Testing the hand over to the Omarchy package'
handover="$fixture/handover"
mkdir -p -- "$handover"/{base,omarchy,pacman,curl}
for tool in uname cut grep tar zstd sha256sum bash cmp diff find flock; do
    ln -s -- "$(command -v "$tool")" "$handover/base/$tool"
done
cat > "$handover/omarchy/omarchy" <<'STUB'
#!/bin/sh
printf '%s\n' "omarchy $*" >> "$HANDOVER_LOG"
exit "${PODS_TEST_OMARCHY_STATUS:-0}"
STUB
cat > "$handover/pacman/pacman" <<'STUB'
#!/bin/sh
[ "${LC_ALL:-}" = C ] || exit 9
case "$*" in
    '-Sl omarchy')
        printf '%s\n' "${PODS_TEST_LISTING:-}"
        [ "${PODS_TEST_SYNC_FAIL:-0}" = 0 ] || exit 1
        ;;
    '-Q pods')
        [ "${PODS_TEST_INSTALLED:-0}" = 1 ] || exit 1
        printf 'pods 1.0.0-1\n'
        ;;
    '-Qo /usr/bin/pods')
        if [ -z "${PODS_TEST_OWNER:-}" ]; then
            printf 'error: No package owns /usr/bin/pods\n' >&2
            exit 1
        fi
        printf '/usr/bin/pods is owned by %s\n' "$PODS_TEST_OWNER"
        ;;
    *) exit 8 ;;
esac
STUB
cat > "$handover/curl/curl" <<'STUB'
#!/bin/sh
printf '%s\n' "curl $*" >> "$HANDOVER_LOG"
exit 22
STUB
chmod 0755 -- "$handover"/{omarchy,pacman,curl}/*
export HANDOVER_LOG="$handover/calls.log"
all_stubs="$handover/omarchy:$handover/pacman:$handover/curl:$handover/base"
listed='omarchy sample-bin 1.3.1-1
omarchy pods 1.0.0-1
omarchy widget 0.4.3-1 [installed]'
sentence='Pods installs from the Omarchy package, and updates come with omarchy update.'
shell=$(command -v sh)
# Usage: web_run PATH [NAME=VALUE ...] [-- INSTALLER ARGUMENTS], always without PODS_BASE_URL.
web_run() {
    local path=$1
    local -a assignments=()
    shift
    while (($#)) && [[ $1 != -- ]]; do
        assignments+=("$1")
        shift
    done
    if (($#)); then shift; fi
    : > "$HANDOVER_LOG"
    env -u PODS_BASE_URL LC_ALL=C.UTF-8 PATH="$path" "${assignments[@]}" "$shell" "$web_install" "$@"
}
# Passes when the web installer took today's path: it asked GitHub for the latest release and never called omarchy.
expect_todays_path() {
    expect_error 'could not resolve the latest Pods release' web_run "$@"
    grep -Fqx "curl -q --globoff --fail --silent --show-error --proto =https --tlsv1.2 --max-time 120 --output /dev/null --write-out %{redirect_url} https://github.com/superultrainc/pods/releases/latest" "$HANDOVER_LOG"
    if grep -q '^omarchy ' "$HANDOVER_LOG"; then return 1; fi
}

for status in 0 7; do
    result=0
    web_run "$all_stubs" PODS_TEST_LISTING="$listed" PODS_TEST_OMARCHY_STATUS="$status" > result.log 2>&1 || result=$?
    ((result == status))
    printf '%s\n' "$sentence" | cmp -- - result.log
    printf 'omarchy pkg add pods\n' | cmp -- - "$HANDOVER_LOG"
done
web_run "$all_stubs" PODS_TEST_LISTING="$listed" -- --dry-run > result.log 2>&1
printf '%s\nWould run omarchy pkg add pods\n' "$sentence" | cmp -- - result.log
[[ ! -s $HANDOVER_LOG ]]
# The last line arrives late, so a hand over that leaves before reading it breaks the writer's pipe.
: > "$HANDOVER_LOG"
late_line_delay=1
{ head -n -1 -- "$web_install"; sleep "$late_line_delay"; tail -n 1 -- "$web_install"; } |
    env -u PODS_BASE_URL LC_ALL=C.UTF-8 PATH="$all_stubs" PODS_TEST_LISTING="$listed" "$shell" > result.log 2>&1
printf '%s\n' "$sentence" | cmp -- - result.log
printf 'omarchy pkg add pods\n' | cmp -- - "$HANDOVER_LOG"
expect_todays_path "$all_stubs" PODS_TEST_LISTING='extra pods 3.3.0-1'
expect_todays_path "$all_stubs" PODS_TEST_LISTING='omarchy pods-extra 1.0-1'
expect_todays_path "$all_stubs" PODS_TEST_LISTING='omarchy pod 1.0-1'
expect_todays_path "$all_stubs" PODS_TEST_LISTING='omarchy sample-bin 1.3.1-1'
expect_todays_path "$all_stubs" PODS_TEST_LISTING="$listed" PODS_TEST_SYNC_FAIL=1
expect_todays_path "$handover/omarchy:$handover/curl:$handover/base" PODS_TEST_LISTING="$listed"
expect_todays_path "$handover/pacman:$handover/curl:$handover/base" PODS_TEST_LISTING="$listed"
web_run "$all_stubs" PODS_TEST_LISTING="$listed" -- --version "v$version" --dry-run > result.log 2>&1
printf 'Would download %s and %s.sha256\n' "https://github.com/superultrainc/pods/releases/download/v$version/$archive" \
    "https://github.com/superultrainc/pods/releases/download/v$version/$archive" | cmp -- - result.log
[[ ! -s $HANDOVER_LOG ]]
: > "$HANDOVER_LOG"
expect_error '--version is required with PODS_BASE_URL' env LC_ALL=C.UTF-8 PATH="$all_stubs" PODS_TEST_LISTING="$listed" "$shell" "$web_install"
[[ ! -s $HANDOVER_LOG ]]

"$install" --binary "$fixture/pods-good"
# Captures every name, mode, size, nanosecond modify time and byte below the home fixture; access and change times stay out, as a read moves the first.
home_snapshot() {
    tar --format=posix --pax-option=delete=atime,delete=ctime --sort=name --numeric-owner -C "$fixture" -cf - home | sha256sum
}
home_before=$(home_snapshot)
commands_before=$(wc -l < "$TEST_COMMANDS")
expect_error 'pods: the pods package owns Pods on this machine, so update it with omarchy update and remove it with omarchy pkg drop pods' \
    env LC_ALL=C.UTF-8 PATH="$handover/pacman:$PATH" PODS_TEST_INSTALLED=1 PODS_TEST_OWNER='pods 1.0.0-1' "$install" --binary "$fixture/pods-good"
[[ $(< result.log) == 'pods: the pods package owns Pods on this machine, so update it with omarchy update and remove it with omarchy pkg drop pods' ]]
[[ $(home_snapshot) == "$home_before" && $(wc -l < "$TEST_COMMANDS") == "$commands_before" ]]
# A purge would delete the package's setup marker, so the next login would enable a daemon the user disabled.
mkdir -p -- "$XDG_CONFIG_HOME/pods" "$XDG_STATE_HOME/pods"
touch -- "$XDG_CONFIG_HOME/pods/package-setup.done"
printf 'prefs\n' > "$XDG_CONFIG_HOME/pods/prefs.json"
printf 'keys\n' > "$XDG_STATE_HOME/pods/keys.json"
home_before=$(home_snapshot)
commands_before=$(wc -l < "$TEST_COMMANDS")
expect_error 'Remove it with omarchy pkg drop pods' \
    env LC_ALL=C.UTF-8 PATH="$handover/pacman:$PATH" PODS_TEST_INSTALLED=1 PODS_TEST_OWNER='pods 1.0.0-1' "$uninstall" --purge
[[ $(home_snapshot) == "$home_before" && $(wc -l < "$TEST_COMMANDS") == "$commands_before" ]]
remove_fixture_tree "$XDG_CONFIG_HOME/pods"
remove_fixture_tree "$XDG_STATE_HOME/pods"
"$uninstall"
for owner in '' 'pods-extra 1.0-1' 'other 2.0-1'; do
    env LC_ALL=C.UTF-8 PATH="$handover/pacman:$PATH" PODS_TEST_INSTALLED=1 PODS_TEST_OWNER="$owner" "$install" --binary "$fixture/pods-good"
    [[ $("$HOME/.local/bin/pods" --version) == "pods $version" ]]
    "$uninstall"
done
env LC_ALL=C.UTF-8 PATH="$handover/pacman:$PATH" PODS_TEST_INSTALLED=0 PODS_TEST_OWNER='pods 1.0.0-1' "$install" --binary "$fixture/pods-good"
[[ $("$HOME/.local/bin/pods" --version) == "pods $version" ]]
"$uninstall"

printf '%s\n' 'Testing a home folder whose path holds a space'
spaced="$fixture/home with space"
mkdir -p -- "$spaced"
spaced_env=(env HOME="$spaced" XDG_CONFIG_HOME="$spaced/config" XDG_DATA_HOME="$spaced/data" XDG_STATE_HOME="$spaced/state" PODS_SKIP_SERVICE=1 SHELL=/bin/bash)
"${spaced_env[@]}" "$install" --binary "$fixture/pods-good" > result.log 2>&1
[[ $(readlink -- "$spaced/.local/bin/pods") == "$spaced/data/pods/app/current/bin/pods" ]]
[[ $("$spaced/.local/bin/pods" --version) == "pods $version" ]]
# shellcheck disable=SC2016 # the rc file's own text, matched literally
grep -Fqx 'export PATH="$HOME/.local/bin:$PATH"' "$spaced/.bashrc"
"${spaced_env[@]}" "$uninstall"
[[ ! -e $spaced/data/pods/app && ! -L $spaced/.local/bin/pods ]]
