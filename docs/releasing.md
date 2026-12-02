# Releasing Pods

The steps a maintainer follows to publish a Pods release.

## What a release is

A release is a `v*` tag pushed to `superultrainc/pods`. The release workflow
(`.github/workflows/release.yml`) builds, proves and publishes it.

The tag must be `v` followed by the version the binary prints. `pods --version`
prints `pods 1.0.0` when `crates/daemon/Cargo.toml` says `version = "1.0.0"`,
so that release is tagged `v1.0.0`. The build job fails on any other tag.

Push no release candidate tags. The workflow marks a version with a hyphen as a
prerelease, and the first public tag is `v1.0.0`.

## One time setup

1. Make a key pair that belongs to Pods alone, on your own machine, in a new
   folder under `/tmp`, so the secret half cannot be committed by mistake. The
   `-W` form has no password, which unattended signing needs. Run steps 1 to 5
   in the same shell, because the later steps read `$key_dir`.

   ```sh
   key_dir=$(mktemp -d /tmp/pods-release.XXXXXX) && (
       umask 077
       minisign -G -W -p "$key_dir/pods-release.pub" -s "$key_dir/pods-release.key"
   )
   ```

2. Copy `"$key_dir/pods-release.pub"` to `packaging/pods-release.pub` in the
   checkout and commit it through a normal pull request.
   `packaging/verify-release.sh` checks every signature against this file.
3. In the repository settings, create an environment named `release` and
   allow only `v*` tags to deploy to it. Add a tag ruleset named
   `release tags` for `v*` that restricts creating, updating and deleting
   those tags to the repository admins and the release maintainer. Set its
   enforcement status to Active. The ruleset is the guard, because the
   environment has no required reviewer.
4. Store the secret half as the environment secret `PODS_MINISIGN_KEY`. Read
   it from the file, so it never appears on a command line.

   ```sh
   gh secret set PODS_MINISIGN_KEY --env release --repo superultrainc/pods < "$key_dir/pods-release.key"
   ```

5. Keep one offline copy of `"$key_dir/pods-release.key"` in a password
   manager, then delete that file. Never commit the secret half, never paste
   it into a command line and never share it.

## Before the tag

1. The version in `crates/daemon/Cargo.toml` is the one to release, and it is
   merged to `main`.
2. CI is green on `main` for that commit. The `ci-ok` job of the CI workflow
   sums up every other job.
3. From the Pods checkout root, select the successful Release workflow run on
   `main` for the exact commit whose CI you checked. Copy its numeric run ID.
   The recipe check needs rootless Podman, network access to the Arch and
   Omarchy mirrors, and Omarchy's package repository checked out as
   `../omarchy-pkgs`, which the first command brings up to date. It checks
   for upstream recipe drift, uses `vercmp` to
   reject candidates older than live `omarchy/pods`, and verifies an in-place
   upgrade on each of `stable`, `rc`, and `edge`. Keep the same shell for
   step 4 and the tag step, and proceed after the recipe check passes.

   ```sh
   git -C ../omarchy-pkgs pull --ff-only &&
       printf 'Release workflow run ID: ' &&
       read -r release_run_id &&
       release_commit=$(gh run view "$release_run_id" --repo superultrainc/pods --json headSha --jq .headSha) &&
       release_artifacts=$(mktemp -d) &&
       gh run download "$release_run_id" --repo superultrainc/pods --name pods-x86_64 --dir "$release_artifacts" &&
       packaging/ci/omarchy-recipe-check.sh "$release_artifacts"/pods-linux-x86_64-*.tar.zst ../omarchy-pkgs
   ```

4. Check mixed-version compatibility for `pacman -Syu`; the first release has
   no previous one and skips this step. Work in the step 3 shell, on an
   Omarchy desktop that runs the previous release from `omarchy/pods`, with
   the AirPods connected and the bar widget showing. Note what
   `pods-ctl status` and the widget show. Then save the state folder, stop the
   packaged daemon and run the candidate in its place on the previous
   release's untouched `~/.local/state/pods/{settings,keys,case}.json` files.

   ```sh
   candidate=$(mktemp -d) &&
       state=${XDG_STATE_HOME:-$HOME/.local/state}/pods &&
       cp -a -- "$state" "$candidate/state" &&
       tar -xf "$release_artifacts"/pods-linux-x86_64-*.tar.zst -C "$candidate" &&
       systemctl --user stop podsd.service &&
       "$candidate"/pods-linux-x86_64-*/bin/pods daemon
   ```

   The daemon must print no line that starts with `prefs:`, `keys:` or
   `case:`, since each one reports trouble with those files. In a second
   terminal, the installed `pods-ctl status` and the widget must show the same
   settings, battery and case as before, and a listening mode change and a
   setting change made from the widget must both take effect. Stop the
   candidate with Ctrl-C, then move the state it leaves aside, put the saved
   state back and restart the packaged daemon.

   ```sh
   mv -- "$state" "$candidate/state-after-run" &&
       cp -a -- "$candidate/state" "$state" &&
       systemctl --user start podsd.service
   ```

## Push the tag

The tag goes on the commit the recipe check proved, which `$release_commit`
holds from the step before. After `build` and `prove` pass, the workflow signs
and publishes the tagged release with no approval step. Push the tag only when
the release is ready.

```sh
git fetch origin main &&
    git merge-base --is-ancestor "$release_commit" FETCH_HEAD &&
    git tag v1.0.0 "$release_commit" &&
    git push origin refs/tags/v1.0.0
```

`publish` checks that ancestry again against `origin/main` and refuses to sign
a tag that is not on `main`.

The release workflow runs three jobs.

1. `build` builds both architectures, fails when the tag and the binary
   version disagree, and packs one archive per architecture.
2. `prove` checks each archive's checksum and manifest, then runs the end to
   end tests against the packed binary, the slow ones included on a tag.
3. `publish` runs only on the push of a `v*` tag, not on a manual dispatch, and
   starts as soon as `build` and `prove` pass. No approval step holds it, so a
   pushed `v*` tag on `main` is a release.

## What the publish job does

1. Verifies that the tagged commit is an ancestor of `origin/main` and stops
   before signing if it is not.
2. Signs both archives with `PODS_MINISIGN_KEY`. The signing step writes the
   key to an owner-only temporary file and removes it on exit.
3. Runs `packaging/verify-release.sh`, which checks each archive's SHA-256 and
   its signature against the committed `packaging/pods-release.pub`.
4. Copies `packaging/web-install.sh` to `install.sh`.
5. Attests the archives, their checksums, their signatures and `install.sh`.
6. Publishes the GitHub release with 7 assets. The `gh release create` line
   names three files per architecture, `pods-linux-<arch>-<version>.tar.zst`
   and its `.sha256` and `.minisig`, for `x86_64` and `aarch64`, which makes
   6, plus `install.sh`.

## Check a published release by hand

Run these from the root of the checkout.

```sh
gh release download v1.0.0 --repo superultrainc/pods --dir release-check
cd release-check
sha256sum --check --strict pods-linux-x86_64-1.0.0.tar.zst.sha256
minisign -Vm pods-linux-x86_64-1.0.0.tar.zst -p ../packaging/pods-release.pub
```

`minisign` reads the signature from the `.minisig` file next to the archive.
Repeat the last two lines for `aarch64`.

## How the Omarchy package follows

The `pods` recipe is live in `omacom/omarchy-pkgs` under `pkgbuilds/pods`.
For recipe changes, follow
[Submitting to Omarchy](../packaging/omarchy/pods/README.md#submitting-to-omarchy).

The recipe's watch holds stable releases for 24 hours after
publication and skips drafts and prereleases. Omarchy proposes a bump for a
newer eligible version and auto-merges when its build checks pass. The fast
ring publishes the package to edge, rc and stable. Omarchy machines get it with
`omarchy update`.

## Pull a bad release

Inside the 24 hours, before the bump, take the release out of the watch's sight.
Run one of these two commands, not both. Either mark it as a prerelease:

```sh
gh release edit v1.0.1 --repo superultrainc/pods --prerelease
```

or delete it:

```sh
gh release delete v1.0.1 --repo superultrainc/pods
```

The watch considers the highest eligible stable version after the hold and
opens a bump only when that version is newer than the recipe. A release marked
prerelease also drops out of `releases/latest`, which the README installer
uses. If no stable release remains, that installer URL is unavailable. Ship the
fix as a new version.
