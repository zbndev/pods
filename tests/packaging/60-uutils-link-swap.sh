#!/usr/bin/env bash
[[ -f ${fixture:-}/.pods-packaging-fixture ]] || { printf '%s: run tests/packaging.sh, which makes the fixture this part writes into\n' "${BASH_SOURCE[0]}" >&2; exit 1; }

(
    printf '%s\n' 'Testing installer link swaps with uutils mv behavior'
    export PODS_TEST_REAL_MV PODS_TEST_REAL_LN
    PODS_TEST_REAL_MV=$(command -v mv)
    PODS_TEST_REAL_LN=$(command -v ln)
    mkdir -- uutils
    cat > uutils/mv <<'STUB'
#!/usr/bin/env bash
set -eu
case ${1:-} in
    -T|-Tf)
        dst=${!#}
        if [[ -L $dst && -d $dst ]]; then
            printf 'uutils mv rejected %s\n' "$dst" >> "$TEST_COMMANDS"
            printf "mv: cannot overwrite directory '%s' with non-directory\n" "$dst" >&2
            exit 1
        fi
        ;;
esac
exec "$PODS_TEST_REAL_MV" "$@"
STUB
    cat > uutils/ln <<'STUB'
#!/usr/bin/env bash
set -eu
if [[ ${1:-} == -sfnT && ${3:-} == "${PODS_TEST_FAIL_LINK_TARGET:-}" ]]; then
    printf "ln: cannot replace symlink '%s'\n" "${!#}" >&2
    exit 1
fi
exec "$PODS_TEST_REAL_LN" "$@"
STUB
    chmod 0755 -- uutils/{mv,ln}
    export PATH="$fixture/uutils:$PATH" PODS_SKIP_PACKAGES=1

    "$install" --binary "$fixture/pods-good" > result.log 2>&1
    [[ $(readlink -- "$app/current") == "$version" && ! -L $app/previous ]]
    run_start=$(wc -l < "$TEST_COMMANDS")
    "$good/install.sh" > result.log 2>&1
    [[ $(readlink -- "$app/current") == "$upgrade" && $(readlink -- "$app/previous") == "$version" ]]
    if grep -F 'cannot overwrite directory' result.log; then exit 1; fi
    run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
    grep -Fxq -- "uutils mv rejected $app/current" <<< "$run_commands"

    printf '%s\n' 'Testing health-check rollback with uutils mv behavior'
    run_start=$(wc -l < "$TEST_COMMANDS")
    expect_error 'failed health check' "$third_failed/install.sh"
    if grep -F 'cannot overwrite directory' result.log; then exit 1; fi
    [[ $(readlink -- "$app/current") == "$upgrade" && $(readlink -- "$app/previous") == "$version" ]]
    [[ -d $app/$version && -d $app/$upgrade && ! -e $app/$third ]]
    run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
    grep -Fxq -- "$third" <<< "$run_commands"
    grep -Fxq -- "uutils mv rejected $app/previous" <<< "$run_commands"

    run_start=$(wc -l < "$TEST_COMMANDS")
    "$third_good/install.sh" > result.log 2>&1
    [[ $(readlink -- "$app/current") == "$third" && $(readlink -- "$app/previous") == "$upgrade" ]]
    [[ ! -e $app/$version && -d $app/$upgrade && -d $app/$third ]]
    if grep -F 'cannot overwrite directory' result.log; then exit 1; fi
    run_commands=$(tail -n "+$((run_start + 1))" "$TEST_COMMANDS")
    grep -Fxq -- "uutils mv rejected $app/current" <<< "$run_commands"
    grep -Fxq -- "uutils mv rejected $app/previous" <<< "$run_commands"

    printf '%s\n' 'Testing link-swap cleanup when both mv and ln fail'
    expect_error "mv: cannot overwrite directory '$app/current' with non-directory" \
        env PODS_TEST_FAIL_LINK_TARGET="$version" "$install" --binary "$fixture/pods-good"
    grep -Fq -- "ln: cannot replace symlink '$app/current'" result.log
    [[ $(readlink -- "$app/current") == "$third" && $(readlink -- "$app/previous") == "$upgrade" && ! -e $app/$version ]]
    link_scratch=$(find "$HOME" -name '.pods-link.*' -print)
    [[ -z $link_scratch ]]
)
