#!/usr/bin/env bash
# Source install, upgrade, rollback, and initial uninstall purge cases; sourced by tests/packaging.sh.
[[ -f ${fixture:-}/.pods-packaging-fixture ]] || { printf '%s: run tests/packaging.sh, which makes the fixture this part writes into\n' "${BASH_SOURCE[0]}" >&2; exit 1; }

printf '%s\n' 'Testing source checkout, legacy migration, and PATH idempotency'
expect_error 'missing executable' "$install" --binary "$fixture/no-such-binary"
expect_error 'requires one path' "$install" --binary
expect_error 'XDG_RUNTIME_DIR must be an absolute directory' env XDG_RUNTIME_DIR=relative "$install" --binary "$fixture/pods-good"
mkdir -p -- "$XDG_CONFIG_HOME/librepods" "$XDG_STATE_HOME/librepods" \
    "$plugin/io.github.thisisgm.omapods" "$(dirname -- "$shadow")" \
    "$(dirname -- "$default_shadow")" "$XDG_DATA_HOME/applications"
printf 'prefs\n' > "$XDG_CONFIG_HOME/librepods/prefs.json"
printf 'keys\n' > "$XDG_STATE_HOME/librepods/keys.json"
printf 'legacy plugin\n' > "$plugin/io.github.thisisgm.omapods/manifest.json"
printf 'ExecStart=%%h/.local/bin/librepods daemon\n' > "$(dirname -- "$shadow")/librepods.service"
mkdir -p -- "$HOME/.local/bin"
printf 'old binary\n' > "$HOME/.local/bin/librepods"
cp -- "$root/packaging/systemd/podsd.service" "$shadow"
cp -- "$root/packaging/systemd/podsd.service" "$default_shadow"
printf 'custom desktop\n' > "$XDG_DATA_HOME/applications/me.kavishdevar.librepods.desktop"
printf 'export KEEP=1\n' > "$HOME/.bashrc"
printf 'read-only zshrc\n' > "$HOME/.zshrc"
chmod 0444 -- "$HOME/.zshrc"
mkdir -p -- "$XDG_CONFIG_HOME/fish"
"$root/setup" --binary "$fixture/pods-good" > result.log 2>&1
[[ $(readlink -- "$app/current") == "$version" ]]
[[ $(readlink -- "$HOME/.local/bin/pods") == "$app/current/bin/pods" ]]
[[ $(readlink -- "$HOME/.local/bin/pods-ctl") == pods ]]
[[ $("$HOME/.local/bin/pods" --version) == "pods $version" ]]
[[ -f $unit && ! -e $shadow && ! -e $default_shadow && ! -e $(dirname -- "$shadow")/librepods.service ]]
[[ -f $XDG_STATE_HOME/pods/keys.json && -f $XDG_CONFIG_HOME/pods/prefs.json ]]
[[ ! -e $XDG_STATE_HOME/librepods && ! -e $XDG_CONFIG_HOME/librepods ]]
[[ ! -e $HOME/.local/bin/librepods ]]
[[ $(< "$XDG_DATA_HOME/applications/me.kavishdevar.librepods.desktop") == 'custom desktop' ]]
[[ $(readlink -- "$plugin/superwhisper.pods") == "$app/current/plugin" ]]
[[ ! -e $XDG_CONFIG_HOME/omarchy/plugins/superwhisper.pods ]]
[[ -f $plugin/superwhisper.pods/Panel.qml && ! -e $plugin/io.github.thisisgm.omapods ]]
cmp -- "$root/packaging/plugin/README.md" "$plugin/superwhisper.pods/README.md"
[[ $(readlink -- "$gnome_link") == "$app/current/gnome-extension/$gnome_uuid" ]]
[[ -f $gnome_link/extension.js && -f $gnome_link/quickSettings.js && -f $gnome_link/shared.js && -f $gnome_link/metadata.json && -f $gnome_link/stylesheet.css ]]
[[ $(readlink -- "$plasma_link") == "$app/current/plasma-widget/$plasma_id" ]]
cmp -- "$plasma_source/contents/ui/main.qml" "$plasma_link/contents/ui/main.qml"
grep -Fq 'Add Pods to a Plasma panel from Add Widgets' result.log
for model in buds pro max; do
    icon="pods-$model-symbolic.svg"
    cmp -- "$root/packaging/icons/$icon" "$status_icons/$icon"
    cmp -- "$status_icons/$icon" "$gnome_link/$icon"
    cmp -- "$status_icons/$icon" "extracted/$name/gnome-extension/$gnome_uuid/$icon"
done
grep -Fqx "gtk-update-icon-cache -q -t $XDG_DATA_HOME/icons/hicolor" "$TEST_COMMANDS"
grep -Fqx 'legacy plugin' "$HOME/.config"/omarchy/pods-legacy.*/io.github.thisisgm.omapods/manifest.json
grep -Fqx 'systemctl --user disable --now librepods.service' "$TEST_COMMANDS"
grep -Fqx 'omarchy plugin disable io.github.thisisgm.omapods' "$TEST_COMMANDS"
grep -Fqx 'omarchy-shell -q shell rescanPlugins' "$TEST_COMMANDS"
grep -Fq 'BlueZ experimental monitoring is off' result.log
if grep -Fq 'Pods could not ask BlueZ about hci0' result.log; then exit 1; fi
# A home copy on Omarchy never updates, so the installer must name the package that does.
grep -Fq 'omarchy pkg add pods' result.log
[[ $(< "$HOME/.zshrc") == 'read-only zshrc' ]]
chmod 0644 -- "$HOME/.zshrc"
printf '%s\n' 'Testing that supported BlueZ monitoring needs no hint'
PODS_TEST_MONITOR=1 "$install" --binary "$fixture/pods-good" > result.log 2>&1
if grep -Fq -e 'Pods could not ask BlueZ about hci0' -e 'BlueZ experimental monitoring is off' result.log; then exit 1; fi
[[ $(grep -Fxc -- "$marker" "$HOME/.bashrc") == 1 ]]
[[ $(grep -Fxc -- "$marker" "$HOME/.zshrc") == 1 ]]
[[ $(grep -Fxc 'omarchy plugin enable superwhisper.pods' "$TEST_COMMANDS") == 1 ]]
[[ $(grep -Fxc "gnome-extensions enable $gnome_uuid" "$TEST_COMMANDS") == 1 ]]
grep -Fqx -- "$marker" "$XDG_CONFIG_HOME/environment.d/60-pods-path.conf"
grep -Fqx -- "$marker" "$XDG_CONFIG_HOME/fish/conf.d/pods.fish"

printf '%s\n' 'Testing upgrade and rollback after a failed health check'
failed=$("$pack" --version "$upgrade" --binary "$fixture/pods-bad" --output "$fixture/failed-dist" --tree-only)
expect_error 'failed health check' "$failed/install.sh"
[[ $(readlink -- "$app/current") == "$version" && ! -e $app/$upgrade ]]
[[ $(readlink -- "$plasma_link") == "$app/current/plasma-widget/$plasma_id" && -f $plasma_link/metadata.json ]]
[[ ! -L $app/previous && $("$HOME/.local/bin/pods" --version) == "pods $version" ]]
[[ $(tail -n 1 "$TEST_COMMANDS") == "$version" ]]
good=$("$pack" --version "$upgrade" --binary "$fixture/pods-upgrade" --output "$fixture/upgrade-dist" --tree-only)
"$good/install.sh"
[[ $(readlink -- "$app/current") == "$upgrade" && $(readlink -- "$app/previous") == "$version" ]]
cmp -- "$root/packaging/plugin/README.md" "$plugin/superwhisper.pods/README.md"

printf '%s\n' 'Testing shell PATH setup on fresh homes, upgrade, and purge'
(
    # Keep the host's fish and pods out of the fixture PATH.
    mkdir -- "$fixture/shell-tools" "$fixture/fish-tools"
    IFS=: read -ra shell_tool_dirs <<< "$PATH"
    for dir in "${shell_tool_dirs[@]}"; do
        [[ $dir == /?* ]] || continue
        for program in "$dir"/*; do
            program_name=${program##*/}
            if [[ $program_name != fish && $program_name != pods && -f $program && -x $program && ! -e $fixture/shell-tools/$program_name ]]; then
                ln -s -- "$program" "$fixture/shell-tools/$program_name"
            fi
        done
    done
    printf '#!/bin/sh\nexit 0\n' > "$fixture/fish-tools/fish"
    chmod 0755 -- "$fixture/fish-tools/fish"
    shell_path="$fixture/shell-tools"

    shell_home() {
        shell_home_path="$fixture/shell-$1"
        shell_config="$shell_home_path/config"
        shell_env=(env -u ZDOTDIR SHELL=/bin/sh HOME="$shell_home_path" PATH="$shell_path" PODS_SKIP_SERVICE=1
            XDG_CONFIG_HOME="$shell_config" XDG_DATA_HOME="$shell_home_path/data" XDG_STATE_HOME="$shell_home_path/state"
            XDG_RUNTIME_DIR="$shell_home_path/runtime" TEST_COMMANDS="$shell_home_path/commands.log")
        mkdir -p -- "$shell_home_path/runtime"
    }

    check_no_shell_files() {
        local file unexpected=0
        for file in "$shell_home_path/.bashrc" "$shell_home_path/.zshrc" "$shell_config/fish/conf.d/pods.fish"; do
            if [[ -e $file || -L $file ]]; then
                printf 'Unexpected shell PATH file: %s\n' "$file" >&2
                unexpected=1
            fi
        done
        ((unexpected == 0)) && grep -Fqx -- "$marker" "$shell_config/environment.d/60-pods-path.conf"
    }

    shell_home reported-zsh
    mkdir -- "$shell_home_path/zsh"
    "${shell_env[@]}" SHELL=/usr/bin/zsh ZDOTDIR="$shell_home_path/zsh" PATH="$shell_path:$shell_home_path/.local/bin" \
        "$install" --binary "$fixture/pods-good" > result.log 2>&1
    check_no_shell_files
    [[ ! -e $shell_home_path/zsh/.zshrc ]]
    [[ $(PATH="$shell_path:$shell_home_path/.local/bin" command -v pods) == "$shell_home_path/.local/bin/pods" ]]

    for bash_case in bash bash-on-path; do
        shell_home "$bash_case"
        install_path=$shell_path
        # The folder is on the installer's PATH alone, so the next shell below still needs the block.
        if [[ $bash_case == bash-on-path ]]; then install_path+=:$shell_home_path/.local/bin; fi
        "${shell_env[@]}" SHELL=/bin/bash PATH="$install_path" "$install" --binary "$fixture/pods-good" > result.log 2>&1
        grep -Fqx -- "$marker" "$shell_home_path/.bashrc"
        [[ ! -e $shell_home_path/.zshrc && ! -e $shell_config/fish ]]
        [[ $("${shell_env[@]}" BASH_ENV="$shell_home_path/.bashrc" bash -c 'command -v pods') == "$shell_home_path/.local/bin/pods" ]]
    done

    for zsh_case in home trailing-slash symlink; do
        shell_home "zsh-uses-$zsh_case"
        zsh_dir=$shell_home_path
        case $zsh_case in
            trailing-slash) zsh_dir+=/ ;;
            symlink) zsh_dir="$shell_home_path/zsh"; ln -s -- "$shell_home_path" "$zsh_dir" ;;
        esac
        "${shell_env[@]}" SHELL=/usr/bin/zsh ZDOTDIR="$zsh_dir" "$install" --binary "$fixture/pods-good" > result.log 2>&1
        grep -Fqx -- "$marker" "$shell_home_path/.zshrc"
        [[ ! -e $shell_home_path/.bashrc && ! -e $shell_config/fish ]]
    done

    shell_home zsh-uses-other-directory
    mkdir -- "$shell_home_path/zsh"
    # This zsh never reads the ~/.bashrc that gets the block, so the closing text must name the folder.
    printf 'export KEEP=1\n' > "$shell_home_path/.bashrc"
    "${shell_env[@]}" SHELL=/usr/bin/zsh ZDOTDIR="$shell_home_path/zsh" "$install" --binary "$fixture/pods-good" > result.log 2>&1
    grep -Fqx -- "$marker" "$shell_home_path/.bashrc"
    [[ ! -e $shell_home_path/.zshrc && ! -e $shell_home_path/zsh/.zshrc && ! -e $shell_config/fish ]]
    grep -Fqx "Installed Pods $version. Reopen your shell. If it does not find pods, add ~/.local/bin to your PATH." result.log

    for fish_source in binary directory; do
        shell_home "fish-$fish_source"
        fish_path=$shell_path
        if [[ $fish_source == binary ]]; then
            fish_path="$fixture/fish-tools:$shell_path"
        else
            mkdir -p -- "$shell_config/fish"
        fi
        "${shell_env[@]}" SHELL=/usr/bin/fish PATH="$fish_path" "$install" --binary "$fixture/pods-good" > result.log 2>&1
        grep -Fqx -- "$marker" "$shell_config/fish/conf.d/pods.fish"
        [[ ! -e $shell_home_path/.bashrc && ! -e $shell_home_path/.zshrc ]]
    done

    shell_home sh-login
    "${shell_env[@]}" "$install" --binary "$fixture/pods-good" > result.log 2>&1
    check_no_shell_files

    # Seed the files v1.0.12 wrote regardless of the login shell.
    mkdir -p -- "$shell_config/fish/conf.d"
    shell_close_line='# <<< Pods: pods on PATH <<<'
    for rc_name in .bashrc .zshrc; do
        # shellcheck disable=SC2016 # the rc file's own text, written literally
        printf 'export KEEP=1\n%s\n%s\n%s\n' "$marker" 'export PATH="$HOME/.local/bin:$PATH"' "$shell_close_line" > "$shell_home_path/$rc_name"
        cp -- "$shell_home_path/$rc_name" "$shell_home_path/$rc_name.before"
    done
    fish_file="$shell_config/fish/conf.d/pods.fish"
    # shellcheck disable=SC2016 # the fish file's own text, written literally
    printf '%s\n%s\n%s\n' "$marker" 'fish_add_path "$HOME/.local/bin"' "$shell_close_line" > "$fish_file"
    cp -- "$fish_file" "$shell_home_path/pods.fish.before"
    "${shell_env[@]}" "$good/install.sh" > result.log 2>&1
    [[ $("${shell_env[@]}" "$shell_home_path/.local/bin/pods" --version) == "pods $upgrade" ]]
    cmp -- "$shell_home_path/.bashrc.before" "$shell_home_path/.bashrc"
    cmp -- "$shell_home_path/.zshrc.before" "$shell_home_path/.zshrc"
    cmp -- "$shell_home_path/pods.fish.before" "$fish_file"
    "${shell_env[@]}" "$uninstall" --purge > result.log 2>&1
    printf 'export KEEP=1\n' | cmp -- - "$shell_home_path/.bashrc"
    printf 'export KEEP=1\n' | cmp -- - "$shell_home_path/.zshrc"
    [[ ! -e $fish_file && ! -e $shell_config/environment.d/60-pods-path.conf ]]
)

printf '%s\n' 'Testing that a third version removes only the version folder it superseded'
third=$major.$((minor + 2)).0
write_binary "$fixture/pods-third" "$third" "$status"
write_binary "$fixture/pods-third-bad" "$third" 'schema_version but no JSON'
third_failed=$("$pack" --version "$third" --binary "$fixture/pods-third-bad" --output "$fixture/third-failed-dist" --tree-only)
expect_error 'failed health check' "$third_failed/install.sh"
# The rollback restores both links, so neither earlier version folder goes.
[[ $(readlink -- "$app/current") == "$upgrade" && $(readlink -- "$app/previous") == "$version" ]]
[[ -d $app/$version && -d $app/$upgrade && ! -e $app/$third ]]
third_good=$("$pack" --version "$third" --binary "$fixture/pods-third" --output "$fixture/third-dist" --tree-only)
# A previous link out of the app folder stops the install before it changes anything.
mkdir -- "$fixture/outside-version"
printf 'keep\n' > "$fixture/outside-version/sentinel"
ln -sfn -- "$fixture/outside-version" "$app/previous"
expect_error 'unexpected version symlink' "$third_good/install.sh"
[[ $(< "$fixture/outside-version/sentinel") == keep && -d $app/$version && -d $app/$upgrade ]]
[[ $(readlink -- "$app/current") == "$upgrade" && ! -e $app/$third ]]
ln -sfn -- "$version" "$app/previous"
# A folder staged by hand beside the versions is no folder this run superseded.
mkdir -- "$app/$version-test"
"$third_good/install.sh"
[[ $(readlink -- "$app/current") == "$third" && $(readlink -- "$app/previous") == "$upgrade" ]]
[[ ! -e $app/$version && -d $app/$upgrade && -d $app/$third && -d $app/$version-test ]]
remove_fixture_tree "$app/$version-test"
# The same version again moves no link, so the folder previous names stays.
"$third_good/install.sh"
[[ $(readlink -- "$app/previous") == "$upgrade" && -d $app/$upgrade && -d $app/$third ]]
# A downgrade makes the folder previous named the new current, so it stays.
"$good/install.sh"
[[ $(readlink -- "$app/current") == "$upgrade" && $(readlink -- "$app/previous") == "$third" ]]
[[ -d $app/$upgrade && -d $app/$third ]]

printf '%s\n' 'Testing uninstall ownership, state retention, and purge boundaries'
mkdir -p -- outside
printf 'outside\n' > outside/keys.json
expect_error 'refusing to purge state outside HOME' env XDG_STATE_HOME="$fixture/outside" "$uninstall" --purge
expect_error 'refusing to purge state outside HOME' env PODS_TEST_STATE_DIR="$fixture/outside" "$uninstall" --purge
[[ -f $unit && -f outside/keys.json ]]
printf 'custom PATH file\n' >> "$XDG_CONFIG_HOME/fish/conf.d/pods.fish"
touch "$XDG_RUNTIME_DIR/pods.sock"
printf 'custom icon\n' > "$status_icons/pods-max-symbolic.svg"
run_start=$(wc -l < "$TEST_COMMANDS")
"$root/setup" --uninstall
run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
grep -Fqx 'systemctl --user disable --now podsd.service' <<< "$run_commands"
[[ ! -f $XDG_RUNTIME_DIR/podsd.service.active && ! -f $XDG_RUNTIME_DIR/podsd.service.enabled ]]
[[ -f $XDG_STATE_HOME/pods/keys.json && ! -e $unit && ! -e $app && ! -e $XDG_RUNTIME_DIR/pods.sock ]]
[[ -f $XDG_CONFIG_HOME/pods/prefs.json && -d $XDG_DATA_HOME/pods ]]
[[ ! -L $HOME/.local/bin/pods && ! -L $HOME/.local/bin/pods-ctl && ! -L $plugin/superwhisper.pods ]]
[[ ! -L $gnome_link && ! -e $status_icons/pods-buds-symbolic.svg && ! -e $status_icons/pods-pro-symbolic.svg ]]
[[ ! -L $plasma_link && ! -e $plasma_link ]]
grep -Fqx "gnome-extensions disable $gnome_uuid" "$TEST_COMMANDS"
grep -Fqx 'custom icon' "$status_icons/pods-max-symbolic.svg"
rm -- "$status_icons/pods-max-symbolic.svg"
[[ ! -e $XDG_CONFIG_HOME/environment.d/60-pods-path.conf ]]
grep -Fqx 'custom PATH file' "$XDG_CONFIG_HOME/fish/conf.d/pods.fish"
grep -Fqx 'export KEEP=1' "$HOME/.bashrc"
if grep -Fqx -- "$marker" "$HOME/.bashrc"; then exit 1; fi
"$uninstall" --purge
[[ ! -e $XDG_STATE_HOME/pods && -f outside/keys.json ]]
# The settings migrated from librepods and the emptied data folder go with a purge too.
[[ ! -e $XDG_CONFIG_HOME/pods && ! -e $XDG_DATA_HOME/pods ]]
mkdir -p -- "$XDG_STATE_HOME/pods" "$fixture/outside-state"
printf 'inside\n' > "$XDG_STATE_HOME/pods/keys.json"
ln -s -- "$XDG_STATE_HOME/pods" "$fixture/outside-state/pods"
expect_error 'refusing to purge through a state link' env XDG_STATE_HOME="$fixture/outside-state" "$uninstall" --purge
[[ -L $fixture/outside-state/pods && -f $XDG_STATE_HOME/pods/keys.json ]]
remove_fixture_tree "$fixture/outside-state"
remove_fixture_tree "$XDG_STATE_HOME/pods"

printf '%s\n' 'Testing purge with a Pods state link to a directory inside HOME'
mkdir -- "$HOME/keep"
printf 'unrelated file\n' > "$HOME/keep/sentinel"
ln -s -- "$HOME/keep" "$XDG_STATE_HOME/pods"
expect_error 'refusing to purge through a state link' "$uninstall" --purge
[[ -L $XDG_STATE_HOME/pods && $(< "$HOME/keep/sentinel") == 'unrelated file' ]]
remove_fixture_file "$XDG_STATE_HOME/pods"

printf '%s\n' 'Testing purge with a plain file at the state path'
printf 'not a folder\n' > "$XDG_STATE_HOME/pods"
expect_error 'refusing to purge a state path that is not a directory' "$uninstall" --purge
[[ $(< "$XDG_STATE_HOME/pods") == 'not a folder' ]]
remove_fixture_file "$XDG_STATE_HOME/pods"

printf '%s\n' 'Testing purge with a settings link and with settings outside HOME'
mkdir -- "$HOME/settings"
printf 'prefs\n' > "$HOME/settings/prefs.json"
ln -s -- "$HOME/settings" "$XDG_CONFIG_HOME/pods"
"$uninstall" --purge > result.log 2>&1
[[ -L $XDG_CONFIG_HOME/pods && -f $HOME/settings/prefs.json ]]
grep -Fq "kept settings in $XDG_CONFIG_HOME/pods" result.log
remove_fixture_file "$XDG_CONFIG_HOME/pods"
remove_fixture_tree "$HOME/settings"
mkdir -p -- "$fixture/outside-config/pods"
printf 'prefs\n' > "$fixture/outside-config/pods/prefs.json"
env XDG_CONFIG_HOME="$fixture/outside-config" "$uninstall" --purge > result.log 2>&1
[[ -f $fixture/outside-config/pods/prefs.json ]]
remove_fixture_tree "$fixture/outside-config"

printf '%s\n' 'Testing that PATH cleanup needs no cmp and keeps files with extra newlines or NULs'
remove_fixture_file "$XDG_CONFIG_HOME/fish/conf.d/pods.fish"
"$install" --binary "$fixture/pods-good"
mkdir -- no-cmp
printf '#!/bin/sh\nprintf "cmp was called\\n" >&2\nexit 127\n' > no-cmp/cmp
chmod 0755 -- no-cmp/cmp
printf '\n' >> "$XDG_CONFIG_HOME/environment.d/60-pods-path.conf"
printf '\0' >> "$XDG_CONFIG_HOME/fish/conf.d/pods.fish"
PATH="$fixture/no-cmp:$PATH" "$uninstall" > result.log 2>&1
if grep -Fq 'cmp was called' result.log; then exit 1; fi
[[ -f $XDG_CONFIG_HOME/environment.d/60-pods-path.conf && -f $XDG_CONFIG_HOME/fish/conf.d/pods.fish ]]
if grep -Fqx -- "$marker" "$HOME/.bashrc"; then exit 1; fi
remove_fixture_file "$XDG_CONFIG_HOME/environment.d/60-pods-path.conf"
remove_fixture_file "$XDG_CONFIG_HOME/fish/conf.d/pods.fish"
"$install" --binary "$fixture/pods-good"
PATH="$fixture/no-cmp:$PATH" "$uninstall" > result.log 2>&1
if grep -Fq 'cmp was called' result.log; then exit 1; fi
[[ ! -e $XDG_CONFIG_HOME/environment.d/60-pods-path.conf && ! -e $XDG_CONFIG_HOME/fish/conf.d/pods.fish ]]

printf '%s\n' 'Testing byte-for-byte rc preservation across two install and uninstall cycles'
printf '# Keep my settings\nexport KEEP=1\n' > "$fixture/before.bashrc"
printf 'export KEEP=2\n\n\n' > "$fixture/before.zshrc"
cp -- "$fixture/before.bashrc" "$HOME/.bashrc"
cp -- "$fixture/before.zshrc" "$HOME/.zshrc"
for cycle in first second; do
    printf 'Checking rc files after the %s cycle\n' "$cycle"
    "$install" --binary "$fixture/pods-good" > result.log 2>&1
    grep -Fqx -- "$marker" "$HOME/.bashrc"
    grep -Fqx -- "$marker" "$HOME/.zshrc"
    "$uninstall" > result.log 2>&1
    cmp -- "$fixture/before.bashrc" "$HOME/.bashrc"
    cmp -- "$fixture/before.zshrc" "$HOME/.zshrc"
done

printf '%s\n' 'Testing rc files with an unterminated line, no content, or no file'
printf 'export KEEP=1' > "$HOME/.bashrc"
: > "$HOME/.zshrc"
"$install" --binary "$fixture/pods-good" > result.log 2>&1
grep -Fqx -- 'export KEEP=1' "$HOME/.bashrc"
grep -Fqx -- "$marker" "$HOME/.bashrc"
grep -Fqx -- "$marker" "$HOME/.zshrc"
"$uninstall" > result.log 2>&1
printf 'export KEEP=1\n' | cmp -- - "$HOME/.bashrc"
cmp -- /dev/null "$HOME/.zshrc"
mv -- "$HOME/.zshrc" "$fixture/empty.zshrc"
env -u ZDOTDIR SHELL=/usr/bin/zsh "$install" --binary "$fixture/pods-good" > result.log 2>&1
grep -Fqx -- "$marker" "$HOME/.zshrc"
"$uninstall" > result.log 2>&1
cmp -- /dev/null "$HOME/.zshrc"

printf '%s\n' 'Testing that uninstall leaves rc files with only partial Pods blocks unchanged'
mv -- "$HOME/.bashrc" "$fixture/saved.bashrc"
mv -- "$HOME/.zshrc" "$fixture/saved.zshrc"
# shellcheck disable=SC2016 # the rc file's own text, written literally
export_line='export PATH="$HOME/.local/bin:$PATH"'
close_line='# <<< Pods: pods on PATH <<<'
printf '%s\nexport KEEP=1\n%s\n%s\n%s\n%s\n%s\nexport KEEP=1\n%s' "$marker" "$marker" "$marker" "$close_line" "$export_line" "$close_line" "$marker" > "$HOME/.bashrc"
printf '%s\n%s\nexport KEEP=1\n%s\n%s\n%s\n%s\n%s\n%s\n%s' "$marker" "$export_line" "$marker" "$export_line" "$marker" "$export_line" "$export_line" "$marker" "$export_line" > "$HOME/.zshrc"
cp -- "$HOME/.bashrc" "$fixture/partial.bashrc"
cp -- "$HOME/.zshrc" "$fixture/partial.zshrc"
"$install" --binary "$fixture/pods-good" > result.log 2>&1
cmp -- "$fixture/partial.bashrc" "$HOME/.bashrc"
cmp -- "$fixture/partial.zshrc" "$HOME/.zshrc"
PATH="$fixture/no-cmp:$PATH" "$uninstall" > result.log 2>&1
if grep -Fq 'cmp was called' result.log; then exit 1; fi
cmp -- "$fixture/partial.bashrc" "$HOME/.bashrc"
cmp -- "$fixture/partial.zshrc" "$HOME/.zshrc"

printf '%s\n' 'Testing that removing complete blocks preserves adjacent partial blocks'
for rc in .bashrc .zshrc; do
    {
        printf '%s\n' "$marker" "$export_line" "$close_line"
        cat -- "$fixture/partial$rc"
        printf '\n%s\n%s\n%s\n%s\n%s\n' "$marker" "$export_line" "$marker" "$export_line" "$close_line"
    } > "$HOME/$rc"
done
PATH="$fixture/no-cmp:$PATH" "$uninstall" > result.log 2>&1
if grep -Fq 'cmp was called' result.log; then exit 1; fi
for rc in .bashrc .zshrc; do
    {
        cat -- "$fixture/partial$rc"
        printf '\n%s\n%s\n' "$marker" "$export_line"
    } | cmp -- - "$HOME/$rc"
done

printf '%s\n' 'Testing that rc cleanup needs no scratch file in the runtime folder'
mkdir -m 0500 -- "$fixture/read-only-runtime"
for rc in .bashrc .zshrc; do
    {
        cat -- "$fixture/before$rc"
        printf '%s\n' "$marker" "$export_line" "$close_line"
    } > "$HOME/$rc"
done
XDG_RUNTIME_DIR="$fixture/read-only-runtime" "$uninstall" > result.log 2>&1
if grep -Fq 'could not update' result.log; then exit 1; fi
cmp -- "$fixture/before.bashrc" "$HOME/.bashrc"
cmp -- "$fixture/before.zshrc" "$HOME/.zshrc"
mv -f -- "$fixture/saved.bashrc" "$HOME/.bashrc"
mv -f -- "$fixture/saved.zshrc" "$HOME/.zshrc"
remove_fixture_file "$fixture/partial.bashrc"
remove_fixture_file "$fixture/partial.zshrc"

printf '%s\n' 'Testing that install creates a 0700 state directory before podsd starts'
if [[ -d $XDG_STATE_HOME/pods ]]; then remove_fixture_tree "$XDG_STATE_HOME/pods"; fi
mkdir -p -- "$XDG_CONFIG_HOME/pods"
rm -f -- "$XDG_RUNTIME_DIR/podsd.service.state-dir"
expect_error 'failed health check' "$failed/install.sh"
[[ $(< "$XDG_RUNTIME_DIR/podsd.service.state-dir") == 700 ]]
[[ ! -e $XDG_STATE_HOME/pods && ! -L $XDG_STATE_HOME/pods ]]
rm -f -- "$XDG_RUNTIME_DIR/podsd.service.state-dir"
"$install" --binary "$fixture/pods-good" > result.log 2>&1
[[ $(< "$XDG_RUNTIME_DIR/podsd.service.state-dir") == 700 ]]
[[ -d $XDG_STATE_HOME/pods && ! -L $XDG_STATE_HOME/pods && $(stat -c %a -- "$XDG_STATE_HOME/pods") == 700 ]]
"$uninstall" --purge > result.log 2>&1
[[ ! -e $XDG_STATE_HOME/pods && ! -e $XDG_CONFIG_HOME/pods ]]

printf '%s\n' 'Testing that a failed install keeps a state directory it did not create'
mkdir -m 0700 -- "$XDG_STATE_HOME/pods"
expect_error 'failed health check' "$failed/install.sh"
[[ -d $XDG_STATE_HOME/pods && ! -L $XDG_STATE_HOME/pods && $(stat -c %a -- "$XDG_STATE_HOME/pods") == 700 ]]
remove_fixture_tree "$XDG_STATE_HOME/pods"
