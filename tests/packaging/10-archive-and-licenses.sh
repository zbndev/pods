#!/usr/bin/env bash
# Fixture guards, archive checksums, and third-party licence cases; sourced by tests/packaging.sh.
[[ -f ${fixture:-}/.pods-packaging-fixture ]] || { printf '%s: run tests/packaging.sh, which makes the fixture this part writes into\n' "${BASH_SOURCE[0]}" >&2; exit 1; }

printf '%s\n' 'Testing that the suite refuses to delete outside its fixture'
# Every target sits inside the real fixture, so a guard that failed open could only delete there.
probe="$fixture/delete-guard"
mkdir -- "$probe"
touch -- "$probe/.pods-packaging-fixture"
# The guard must accept this, so each refusal against $probe comes from a path check, not the marker.
mkdir -- "$probe/accepted"
fixture=$probe remove_fixture_tree "$probe/accepted"
absent=pods-packaging-absent
ln -s -- "$fixture" "$probe/escape"
fixture=$probe expect_error 'refusing to delete outside the fixture' remove_fixture_tree ''
fixture=$probe expect_error 'refusing to delete outside the fixture' remove_fixture_tree "delete-guard/$absent"
fixture=$probe expect_error 'refusing to delete outside the fixture' remove_fixture_tree "$probe/../$absent"
fixture=$probe expect_error 'refusing to delete outside the fixture' remove_fixture_tree "$probe/escape/$absent"
remove_fixture_file "$probe/escape"
unmarked="$probe/$absent"
mkdir -- "$unmarked"
# The helper sees fixture=$unmarked, a folder with no marker file.
fixture=$unmarked expect_error 'refusing to delete outside the fixture' remove_fixture_tree "$unmarked/inner"

printf '%s\n' 'Testing that the suite refuses a temporary folder with a colon'
# Clearing the inherited environment blocks startup hooks, and the restricted PATH stops a missing refusal at mktemp.
mkdir -- 'co:lon' guard-path
ln -s -- "$(command -v dirname)" "$(command -v realpath)" guard-path/
expect_error 'refusing to run with a colon in the temporary folder' /usr/bin/env -i TMPDIR="$fixture/co:lon" PATH="$fixture/guard-path" "$BASH" "$root/tests/packaging.sh"
printf 'refusing to run with a colon in the temporary folder: %s\n' "$fixture/co:lon" | cmp -- - result.log

printf '%s\n' 'Testing archive reproducibility and bundle checksums'
pack="$root/packaging/package.sh"
"$pack" --binary "$fixture/pods-good" --output "$fixture/fixture-dist" > /dev/null
"$pack" --binary "$fixture/pods-good" --output "$fixture/repeat-dist" > /dev/null
cmp -- "fixture-dist/$archive" "repeat-dist/$archive"
(cd -- fixture-dist && sha256sum -c --strict "$archive.sha256")
mkdir extracted
tar --zstd -xf "fixture-dist/$archive" -C extracted
(cd -- "extracted/$name" && sha256sum -c --strict MANIFEST.sha256 && [[ -x bin/pods ]])
bundle="extracted/$name"
cmp -- "$root/README.md" "$bundle/README.md"
# The plugin folder carries its own README beside Panel.qml, as the stock Omarchy plugins do.
cmp -- "$root/packaging/plugin/README.md" "$bundle/plugin/README.md"
grep -Fqx -- "$(cd -- "$bundle" && sha256sum -- plugin/README.md)" "$bundle/MANIFEST.sha256"
cmp -- "$root/LICENSE" "$bundle/licenses/LICENSE"
cmp -- "$root/packaging/third-party-licenses.txt" "$bundle/licenses/third-party-licenses.txt"
for file in README.md licenses/LICENSE licenses/third-party-licenses.txt; do
    grep -Fqx -- "$(cd -- "$bundle" && sha256sum -- "$file")" "$bundle/MANIFEST.sha256"
done
[[ $(cd -- "$bundle/licenses" && find . -mindepth 1 | sort) == $'./LICENSE\n./third-party-licenses.txt' ]]
for file in podsd.service pods-setup.service setup-user; do
    cmp -- "$root/packaging/package/$file" "$bundle/package/$file"
    grep -Fqx -- "$(cd -- "$bundle" && sha256sum -- "package/$file")" "$bundle/MANIFEST.sha256"
done
[[ $(cd -- "$bundle/package" && find . -mindepth 1 | LC_ALL=C sort) == $'./pods-setup.service\n./podsd.service\n./setup-user' ]]
[[ -x $bundle/package/setup-user && ! -x $bundle/package/podsd.service && ! -x $bundle/package/pods-setup.service ]]
# The packaged unit is the web installer's unit with only its program path changed.
diff -- <(grep -v '^ExecStart=' "$root/packaging/systemd/podsd.service") <(grep -v '^ExecStart=' "$bundle/package/podsd.service")
grep -Fqx 'ExecStart=%h/.local/bin/pods daemon' "$root/packaging/systemd/podsd.service"
grep -Fqx 'ExecStart=/usr/bin/pods daemon' "$bundle/package/podsd.service"
[[ $(grep -c '^ExecStart=' "$bundle/package/podsd.service") == 1 ]]
tar --zstd --numeric-owner -tvf "fixture-dist/$archive" > listing.log
new_entries=8
owned=0
# Sample input: -rw-r--r-- 0/0 1078 1970-01-01 00:00 pods-linux-x86_64-1.0.0/licenses/LICENSE
while read -r _ owner _ _ _ path; do
    case $path in
        "$name"/README.md|"$name"/licenses/|"$name"/licenses/LICENSE|"$name"/licenses/third-party-licenses.txt|\
        "$name"/package/|"$name"/package/podsd.service|"$name"/package/pods-setup.service|"$name"/package/setup-user)
            [[ $owner == 0/0 ]]
            owned=$((owned + 1))
            ;;
    esac
done < listing.log
((owned == new_entries))
bundled_plasma="extracted/$name/plasma-widget/$plasma_id"
for file in metadata.json contents/config/main.xml contents/config/config.qml \
    contents/ui/main.qml contents/ui/PodsModel.js contents/ui/CompactRepresentation.qml \
    contents/ui/FullRepresentation.qml; do
    cmp -- "$plasma_source/$file" "$bundled_plasma/$file"
    grep -Fq -- "  plasma-widget/$plasma_id/$file" "extracted/$name/MANIFEST.sha256"
done
cmp -- "$root/Model.js" "$bundled_plasma/contents/ui/Model.js"
grep -Fq -- "  plasma-widget/$plasma_id/contents/ui/Model.js" "extracted/$name/MANIFEST.sha256"
expected_plasma=$({ cd -- "$plasma_source" && find . -type f; printf './contents/ui/Model.js\n'; } | sort)
[[ $expected_plasma == "$(cd -- "$bundled_plasma" && find . -type f | sort)" ]]
# Sample input: version = "1.0.0" in crates/daemon/Cargo.toml.
repo_version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$root/crates/daemon/Cargo.toml")
grep -Fq "\"Version\": \"$repo_version\"" "$bundled_plasma/metadata.json"
# The Omarchy plugin manager shows this version, and no other check reads it.
grep -Fq "\"version\": \"$repo_version\"" "$root/manifest.json"
# The Nix package repeats the bundle's GNOME extension file list, and no CI job builds the flake.
# Sample input: "$source/$extension"/{extension.js,quickSettings.js,shared.js,metadata.json,stylesheet.css} in common.sh.
gnome_files=$(grep -o '/{extension\.js[^}]*}' "$root/packaging/common.sh")
grep -Fq -- "$gnome_files" "$root/packaging/nix/package.nix"
bad_bundle="$fixture/corrupt/$name"
mkdir corrupt
cp -a -- "extracted/$name" "$bad_bundle"
printf 'corrupt\n' > "$bad_bundle/plugin/Panel.qml"
expect_error 'MANIFEST.sha256' "$bad_bundle/install.sh"
cp -- "extracted/$name/plugin/Panel.qml" "$bad_bundle/plugin/Panel.qml"
printf 'tampered\n' >> "$bad_bundle/licenses/third-party-licenses.txt"
expect_error 'MANIFEST.sha256' "$bad_bundle/install.sh"
cp -- "$bundle/licenses/third-party-licenses.txt" "$bad_bundle/licenses/third-party-licenses.txt"
printf 'stray\n' > "$bad_bundle/licenses/NOTICE"
expect_error 'MANIFEST.sha256' "$bad_bundle/install.sh"
rm -- "$bad_bundle/licenses/NOTICE"
ln -sf -- ../README.md "$bad_bundle/licenses/LICENSE"
expect_error 'unexpected bundle symlink' "$bad_bundle/install.sh"
cp --remove-destination -- "$bundle/licenses/LICENSE" "$bad_bundle/licenses/LICENSE"
ln -sf -- licenses/LICENSE "$bad_bundle/README.md"
expect_error 'unexpected bundle symlink' "$bad_bundle/install.sh"
cp --remove-destination -- "$bundle/README.md" "$bad_bundle/README.md"
manifest="$bad_bundle/MANIFEST.sha256"
mv -- "$bad_bundle/licenses/third-party-licenses.txt" "$fixture/third-party-licenses.txt"
grep -Fv -- '  licenses/third-party-licenses.txt' "$bundle/MANIFEST.sha256" > "$manifest"
expect_error 'licenses/third-party-licenses.txt' "$bad_bundle/install.sh"
mv -- "$fixture/third-party-licenses.txt" "$bad_bundle/licenses/third-party-licenses.txt"
printf 'stray\n' > "$bad_bundle/licenses/NOTICE"
notice_hash=$(cd -- "$bad_bundle" && sha256sum -- licenses/NOTICE)
# Sample input: <64 hex digits><two spaces>licenses/LICENSE, one line per bundle file.
while IFS= read -r line; do
    printf '%s\n' "$line"
    if [[ $line == *'  licenses/LICENSE' ]]; then printf '%s\n' "$notice_hash"; fi
done < "$bundle/MANIFEST.sha256" > "$manifest"
expect_error 'unexpected bundle file: licenses/NOTICE' "$bad_bundle/install.sh"
rm -- "$bad_bundle/licenses/NOTICE"
cp -- "$bundle/MANIFEST.sha256" "$manifest"
mkdir -- "$fixture/licences-aside"
mv -- "$bad_bundle/licenses/LICENSE" "$bad_bundle/licenses/third-party-licenses.txt" "$fixture/licences-aside"
expect_error 'licenses/LICENSE: No such file' "$bad_bundle/install.sh"
mv -- "$fixture/licences-aside/LICENSE" "$fixture/licences-aside/third-party-licenses.txt" "$bad_bundle/licenses"
ln -s -- no-such-notice "$bad_bundle/licenses/NOTICE"
# shellcheck disable=SC2016 # the inner shell expands its own arguments
expect_error 'unexpected bundle file: licenses/NOTICE' \
    bash -c 'cd -- "$1" && source "$2" && bundle_hashes' _ "$bad_bundle" "$root/packaging/common.sh"
remove_fixture_file "$bad_bundle/licenses/NOTICE"
for folder in licenses package; do
    mv -T -- "$bad_bundle/$folder" "$fixture/folder-aside"
    expect_error "bundle is missing the $folder folder" "$bad_bundle/install.sh"
    mv -T -- "$fixture/folder-aside" "$bad_bundle/$folder"
done
for folder in licenses plugin package; do
    printf 'hidden\n' > "$bad_bundle/$folder/.hidden"
    expect_error "unexpected bundle dot file: $folder/.hidden" "$bad_bundle/install.sh"
    remove_fixture_file "$bad_bundle/$folder/.hidden"
done
printf 'stray\n' > "$bad_bundle/package/extra"
expect_error 'unexpected bundle file: package/extra' "$bad_bundle/install.sh"
remove_fixture_file "$bad_bundle/package/extra"
mv -- "$bad_bundle/package/setup-user" "$fixture/setup-user-aside"
expect_error 'expected a regular file: package/setup-user' "$bad_bundle/install.sh"
# A named pipe would block the hash, so a regression times out instead of hanging the suite.
fifo_timeout_s=10
mkfifo -- "$bad_bundle/package/setup-user"
expect_error 'expected a regular file: package/setup-user' timeout "$fifo_timeout_s" "$bad_bundle/install.sh"
remove_fixture_file "$bad_bundle/package/setup-user"
mv -- "$fixture/setup-user-aside" "$bad_bundle/package/setup-user"
for file in podsd.service pods-setup.service setup-user; do
    printf 'tampered\n' >> "$bad_bundle/package/$file"
    expect_error 'MANIFEST.sha256 does not match the files' "$bad_bundle/install.sh"
    cp -- "$bundle/package/$file" "$bad_bundle/package/$file"
done
ln -sf -- ../install.sh "$bad_bundle/package/setup-user"
expect_error 'unexpected bundle symlink' "$bad_bundle/install.sh"
cp --remove-destination -- "$bundle/package/setup-user" "$bad_bundle/package/setup-user"
printf 'corrupt\n' >> "$bad_bundle/plasma-widget/$plasma_id/contents/ui/main.qml"
expect_error 'MANIFEST.sha256' "$bad_bundle/install.sh"
rm -- "$bad_bundle/VERSION"
expect_error 'bundle is missing VERSION' "$bad_bundle/install.sh"

printf '%s\n' 'Testing the third-party licence guard against a changed Cargo.lock'
stale="$fixture/stale"
mkdir -p -- "$stale/crates/daemon"
cp -a -- "$root"/{packaging,Cargo.lock,README.md,LICENSE,manifest.json,*.qml,*.js,preview.png} "$stale"
cp -- "$root/crates/daemon/Cargo.toml" "$stale/crates/daemon"
"$stale/packaging/third-party-licenses.sh" --check
expect_error 'unexpected argument: --verify' "$stale/packaging/third-party-licenses.sh" --check --verify
expect_error 'unexpected argument: --bogus; usage: third-party-licenses.sh [--check | --verify]' "$stale/packaging/third-party-licenses.sh" --bogus
printf '\n[[package]]\nname = "unlisted"\nversion = "0.0.1"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n' >> "$stale/Cargo.lock"
expect_error 'is stale for' "$stale/packaging/package.sh" --binary "$fixture/pods-good" --output "$fixture/stale-dist"

printf '%s\n' 'Testing the third-party licence generator against cargo tree output'
generator="$fixture/generator"
mkdir -p -- "$generator/cargo-stub" "$generator/registry/dual-1.0.0" "$generator/registry/solo-2.0.0"
cp -a -- "$root"/{packaging,Cargo.lock} "$generator"
printf 'dual licence text\n' > "$generator/registry/dual-1.0.0/LICENSE-MIT"
printf 'solo licence text\n' > "$generator/registry/solo-2.0.0/LICENSE"
cat > "$generator/cargo-stub/cargo" <<'STUB'
#!/bin/sh
set -eu
case $1 in
    tree) cat -- "$FAKE_CARGO_TREE" ;;
    metadata) [ -n "${FAKE_CARGO_NO_METADATA:-}" ] || printf '{"manifest_path":"%s/registry/dual-1.0.0/Cargo.toml"},{"manifest_path":"%s/registry/solo-2.0.0/Cargo.toml"}\n' "$FAKE_CARGO_ROOT" "$FAKE_CARGO_ROOT" ;;
esac
STUB
chmod 0755 -- "$generator/cargo-stub/cargo"
fake_cargo=(env PATH="$generator/cargo-stub:$PATH" FAKE_CARGO_TREE="$generator/tree" FAKE_CARGO_ROOT="$generator")
printf 'dual v1.0.0|ISC AND (Apache-2.0 OR ISC)\ndual v1.0.0|ISC AND (Apache-2.0 OR ISC) (*)\npods v1.0.0 (%s/crates/daemon)|MIT\n' "$generator" > "$generator/tree"
"${fake_cargo[@]}" "$generator/packaging/third-party-licenses.sh"
generated="$generator/packaging/third-party-licenses.txt"
separators_per_crate=2
grep -Fqx -- 'dual 1.0.0 (ISC AND (Apache-2.0 OR ISC))' "$generated"
grep -Fqx -- 'dual licence text' "$generated"
[[ $(grep -cx -- '================================================================' "$generated") == "$separators_per_crate" ]]
"$generator/packaging/third-party-licenses.sh" --check
one_crate="$generator/one-crate.txt"
cp -- "$generated" "$one_crate"
printf 'dual v1.0.0|ISC AND (Apache-2.0 OR ISC)\nsolo v2.0.0|MIT\n' > "$generator/tree"
"${fake_cargo[@]}" "$generator/packaging/third-party-licenses.sh"
"${fake_cargo[@]}" "$generator/packaging/third-party-licenses.sh" --verify
two_crates="$generator/two-crates.txt"
cp -- "$generated" "$two_crates"
[[ $(< "$two_crates") == "$(< "$one_crate")"* && $(< "$two_crates") == *'solo licence text' ]]
cp -- "$one_crate" "$generated"
expect_error 'does not match a fresh generation' "${fake_cargo[@]}" "$generator/packaging/third-party-licenses.sh" --verify
cmp -- "$one_crate" "$generated"
expect_error 'unexpected argument: ; usage: third-party-licenses.sh [--check | --verify]' "${fake_cargo[@]}" "$generator/packaging/third-party-licenses.sh" ''
cmp -- "$one_crate" "$generated"
header_lines=3
head -n "$header_lines" "$two_crates" > "$generated"
expect_error 'does not match a fresh generation' "${fake_cargo[@]}" "$generator/packaging/third-party-licenses.sh" --verify
leftover_scratch=$(find "$generator/packaging" -name '.third-party-licenses.*')
[[ -z $leftover_scratch ]]
printf 'pods v1.0.0 (%s/crates/daemon)|MIT\n' "$generator" > "$generator/tree"
expect_error 'cargo tree listed no crates' "${fake_cargo[@]}" "$generator/packaging/third-party-licenses.sh"
printf 'dual v1.0.0|MIT\ngit v0.1.0 (https://example.com/git#abc)|MIT\n' > "$generator/tree"
expect_error 'unsupported crate source: git v0.1.0' "${fake_cargo[@]}" "$generator/packaging/third-party-licenses.sh"
printf 'dual v1.0.0|MIT\nexternal v0.1.0 (/elsewhere/external)|MIT\n' > "$generator/tree"
expect_error 'unsupported crate source: external v0.1.0' "${fake_cargo[@]}" "$generator/packaging/third-party-licenses.sh"
mkdir -- "$generator/digest-stub"
printf '#!/bin/sh\nexit 42\n' > "$generator/digest-stub/sha256sum"
chmod 0755 -- "$generator/digest-stub/sha256sum"
printf 'dual v1.0.0|MIT\n' > "$generator/tree"
expect_error 'could not compute registry digest for' "${fake_cargo[@]}" PATH="$generator/digest-stub:$generator/cargo-stub:$PATH" \
    "$generator/packaging/third-party-licenses.sh"
printf 'header\nheader\nCargo.lock registry digest: \n' > "$generated"
expect_error 'could not compute registry digest for' env PATH="$generator/digest-stub:$PATH" \
    "$generator/packaging/third-party-licenses.sh" --check
expect_error 'listed no manifest paths for' "${fake_cargo[@]}" FAKE_CARGO_NO_METADATA=1 "$generator/packaging/third-party-licenses.sh"
mkdir -- "$generator/sort-stub"
cat > "$generator/sort-stub/sort" <<'STUB'
#!/bin/sh
set -eu
output=$("$FAKE_REAL_SORT" "$@")
[ -z "$output" ] || printf '%s\n' "$output"
case $output in */LICENSE-MIT*) exit 3 ;; esac
STUB
chmod 0755 -- "$generator/sort-stub/sort"
expect_error 'could not list licence files in' "${fake_cargo[@]}" PATH="$generator/sort-stub:$generator/cargo-stub:$PATH" \
    FAKE_REAL_SORT="$(command -v sort)" "$generator/packaging/third-party-licenses.sh"
