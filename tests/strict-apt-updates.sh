#!/usr/bin/env bash
# Shared apt-get update check for workflow tests; callers define fail.

# Sample line is '      - run: sudo apt-get -o APT::Update::Error-Mode=any update && sudo apt-get install ...'.
check_strict_apt_updates() {
    local workflow_path=$1 expected_updates=$2
    local strict_update='apt-get -o APT::Update::Error-Mode=any update'
    local line line_no=0 update_count=0
    while IFS= read -r line || [[ -n $line ]]; do
        line_no=$((line_no + 1))
        [[ $line =~ ^[[:blank:]]*# ]] && continue
        if [[ $line == *apt-get*update* ]]; then
            update_count=$((update_count + 1))
            if [[ $line != *"$strict_update"* || $line == *'apt-get update'* ]]; then
                fail "line $line_no runs apt-get update without Error-Mode=any: $line"
            fi
        fi
    done < "$workflow_path"
    [[ $update_count -eq $expected_updates ]] || fail "expected $expected_updates apt-get update calls in $workflow_path, found $update_count"
}

# Sample lines are '      - run: packaging/ci/apt-install.sh pipewire pipewire-bin' and '          packaging/ci/apt-install.sh shellcheck zstd minisign'.
check_workflow_apt_helper() {
    local workflow_path=$1 expected_calls=$2
    local helper_call='^[[:blank:]]*((- )?run:[[:blank:]]+)?packaging/ci/apt-install\.sh[[:blank:]]+[^[:blank:]]'
    local line line_no=0 call_count=0
    while IFS= read -r line || [[ -n $line ]]; do
        line_no=$((line_no + 1))
        [[ $line =~ ^[[:blank:]]*# ]] && continue
        if [[ $line == *apt-get* ]]; then
            fail "line $line_no calls apt-get directly instead of packaging/ci/apt-install.sh: $line"
        fi
        if [[ $line =~ $helper_call ]]; then
            call_count=$((call_count + 1))
        fi
    done < "$workflow_path"
    [[ $call_count -eq $expected_calls ]] || fail "expected $expected_calls packaging/ci/apt-install.sh calls in $workflow_path, found $call_count"
}
