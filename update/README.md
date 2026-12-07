# `pods update`

A self-update command for source installs of Pods. `pods update` pulls this
repository's current branch, and when there are new commits it rebuilds with
`./setup --from-source` and reinstalls, keeping pairing keys and settings.
When there are none, it prints `No new updates.` and does nothing else.

## Install

Run these after a source install (`./setup --from-source`), from a checkout of
this branch:

```sh
mkdir -p ~/.local/share
install -m 755 update/pods-update.sh ~/.local/share/pods-update.sh
install -m 755 update/pods ~/.local/bin/pods
```

The second command replaces the symlink the installer put at
`~/.local/bin/pods` with the wrapper. That is safe: the wrapper runs the real
binary through the installer's `~/.local/share/pods/app/current/bin/pods`
link, so every later `./setup --from-source` or `pods update` keeps working.
The updater steps the wrapper aside while the installer runs, because the
installer refuses a plain executable at that path.

## Files

- `pods` — the launcher installed at `~/.local/bin/pods`. `update` runs
  `pods-update.sh`; every other argument passes through to the real binary, so
  `pods status`, `pods set ...` and friends behave exactly as before.
- `pods-update.sh` — the updater installed at
  `~/.local/share/pods-update.sh`. It checks out
  `feat/airpods-case-status`, requires a clean tree, pulls with
  `--ff-only`, and only rebuilds when HEAD moved. Set `PODS_SRC` to use a
  checkout somewhere other than `~/src/pods`.

## Uninstall

Remove the two files above and restore the installer's symlink:

```sh
rm ~/.local/bin/pods ~/.local/share/pods-update.sh
ln -s ~/.local/share/pods/app/current/bin/pods ~/.local/bin/pods
```