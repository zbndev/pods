#!/usr/bin/env bash
# Pods fork updater: pulls the fork's feature branch, rebuilds and reinstalls
# from source. Triggered by `pods update` (via the ~/.local/bin/pods wrapper).
# Override the checkout with PODS_SRC=/path/to/checkout.
set -euo pipefail

checkout=${PODS_SRC:-$HOME/src/pods}
wrapper=$HOME/.local/bin/pods
real_binary=$HOME/.local/share/pods/app/current/bin/pods

fail() { printf 'pods update: %s\n' "$*" >&2; exit 1; }

[[ -d $checkout/.git ]] || fail "no Pods checkout at $checkout (set PODS_SRC to move it)"
[[ -x $real_binary ]] || fail "pods is not installed; run ./setup --from-source in $checkout first"

branch=$(git -C "$checkout" rev-parse --abbrev-ref HEAD)
[[ $branch == feat/airpods-case-status ]] ||
    fail "checkout is on '$branch', expected 'feat/airpods-case-status'"
[[ -z $(git -C "$checkout" status --porcelain) ]] ||
    fail "checkout at $checkout has uncommitted changes"

before=$(git -C "$checkout" rev-parse HEAD)

echo "pods update: pulling $branch in $checkout ..."
git -C "$checkout" pull --ff-only || fail "git pull failed (diverged? resolve in $checkout manually)"

if [[ $before == $(git -C "$checkout" rev-parse HEAD) ]]; then
    echo "pods update: No new updates."
    exit 0
fi

# The installer refuses a plain executable at the pods link path, so step the
# wrapper aside while it runs and put it back afterwards.
stash=
if [[ -e $wrapper && ! -L $wrapper ]]; then
    stash=$(mktemp)
    mv "$wrapper" "$stash"
fi
restore() {
    if [[ -n $stash ]]; then
        [[ -e $wrapper && ! -L $wrapper ]] && fail "unexpected file at $wrapper; wrapper left at $stash"
        mv "$stash" "$wrapper"
    fi
}
trap restore EXIT

echo "pods update: rebuilding and reinstalling ..."
(cd "$checkout" && ./setup --from-source)

restore
stash=
trap - EXIT

echo "pods update: done."
exec "$real_binary" --version