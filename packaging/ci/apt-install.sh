#!/usr/bin/env bash
# Bounds apt-get update and download against a slow Ubuntu mirror, drops priority:1 once, then installs untimed.
set -euo pipefail

if (($# == 0)); then
    printf 'Usage: packaging/ci/apt-install.sh PACKAGE...\n' >&2
    exit 2
fi

mirror_list=${APT_MIRROR_LIST:-/etc/apt/apt-mirrors.txt}
first_try_seconds=30   # good day: index 1-2 s, 66 MB in 3-5 s
last_try_seconds=120   # archive.ubuntu.com near 2 MB/s needs about 40 s for 80 MB
no_timeout_seconds=0   # GNU timeout disables the limit at 0

# sudo stays outside timeout so a root timeout signals apt-get directly.
fetch() {
    sudo timeout "$1" apt-get -o APT::Update::Error-Mode=any update &&
        sudo DEBIAN_FRONTEND=noninteractive timeout "$1" apt-get install --yes --no-install-recommends --download-only "${@:2}"
}

if [[ -f $mirror_list ]]; then
    if ! fetch "$first_try_seconds" "$@"; then
        printf 'apt-install: regional mirror failed or too slow, retrying without it\n' >&2
        # Sample line (tab-separated): "http://us-west-2.ec2.archive.ubuntu.com/ubuntu/\tpriority:1".
        sudo sed -i '/\tpriority:1$/d' "$mirror_list"
        fetch "$last_try_seconds" "$@" || {
            status=$?
            printf 'apt-install: every mirror failed or stalled (exit %d)\n' "$status" >&2
            exit "$status"
        }
    fi
else
    # corner: arm64 runners have no mirror list (ports.ubuntu.com), so they keep the image's own retries.
    fetch "$no_timeout_seconds" "$@"
fi

sudo DEBIAN_FRONTEND=noninteractive apt-get install --yes --no-install-recommends --no-download "$@"
