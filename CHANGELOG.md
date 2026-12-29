# Changelog

## [1.0.12] - 2026-12-24

- Add an opt-in "Hide when AirPods are not connected" setting (off by
  default) to the KDE Plasma 6 widget while keeping it visible when the
  daemon is down or unreadable, defer `Plasmoid.status` sync via
  `Qt.callLater` so Escape and icon-click popup closes do not lose to
  Plasma's saved status overwrite, and document panel edit mode and
  System Tray Entries recovery in `README.md` (#137, by @kevcops).

### Thanks

Thanks to @kevcops for adding the KDE Plasma hide-when-disconnected
option and diagnosing the popup `Plasmoid.status` binding bug (#137).

## [1.0.11] - 2026-12-23

- Expose `IconThemePath` on the `org.kde.StatusNotifierItem` D-Bus
  interface pointing to the installed symbolic icon directory (release
  bundle, install prefix, `XDG_DATA_HOME`, or `XDG_DATA_DIRS`), resolved
  once off the async runtime at tray startup with explicit error logging
  and all three model SVGs required, so tray hosts such as Quickshell
  display Pods icons even when started before installation (#133, by
  @chmistdawid).

### Thanks

Thanks to @chmistdawid for adding `IconThemePath` support for tray icon
fallback in hosts such as Quickshell (#133).

## [1.0.10] - 2026-12-22

- Reconnect worn AirPods automatically with bounded 8 s, 16 s, and 30 s
  backoff when BlueZ 5.83+ reports a non-local `Device1.Disconnected`
  reason (`Timeout`, `Remote`, or `Unknown`), driving retries from clock
  deadlines when advert bytes stay unchanged, suspending retries while
  BlueZ holds the device, and preserving manual disconnect holds on local
  disconnects, refused `pods disconnect`, or BlueZ < 5.83 (#130, reported
  in #127 by @mushrowan).
- Fall back to `org.freedesktop.Notifications` over the session D-Bus when
  `omarchy` is absent from `PATH` so battery and link notices work on
  non-Omarchy desktops such as NixOS, GNOME, and KDE (#129, reported in
  #127 by @mushrowan).
- Stop an active microphone uplink immediately on `SIGTERM` and restore
  the PipeWire sink even while audio is playing, preventing stuck uplink
  sessions across daemon restarts while keeping the quiet-sink gate for
  normal stop and suspend paths (#128, reported in #127 by @mushrowan).

### Thanks

Thanks to @mushrowan for reporting the worn-drop reconnect, SIGTERM
uplink stop, and non-Omarchy desktop notification issues on NixOS (#127).

## [1.0.9] - 2026-12-19

- Create `$XDG_STATE_HOME/pods` (`~/.local/state/pods`) with mode `0700`
  before `podsd.service` starts in both `packaging/package/setup-user` and
  `packaging/install.sh` so `systemd` 254+ does not fall back to creating a
  compatibility symlink to the `0755` `~/.config/pods` directory on fresh
  packaged installs or installs with a pre-existing config directory
  (#125, @GonzFC).

### Thanks

Thanks to @GonzFC for diagnosing and fixing the fresh-install state
directory symlink on systemd 254+ (#125).

## [1.0.8] - 2026-12-14

- Remove the fixed 560 px height cap from the Omarchy bar panel so AirPods
  Pro 3 controls (including Adaptive Audio and Ear detection) fit without
  clipping while Omarchy's `KeyboardPanel.fittedContentHeight` still clamps
  to the available screen height on shorter displays (#123, @thisischrys).

### Thanks

Thanks to @thisischrys for diagnosing and fixing the Omarchy bar panel
height clipping (#123).

## [1.0.7] - 2026-12-12

- Security: require BlueZ devices to be paired (and bonded on BlueZ 5.65+,
  while remaining compatible with BlueZ <= 5.64 where `Bonded` is absent)
  before admitting them as AirPods candidates, verify `Paired` and `Bonded`
  before every `Device1.Connect` call, and set `BT_SECURITY_MEDIUM` on every
  outbound AACP and DoAP L2CAP socket so unpaired nearby Bluetooth devices
  cannot impersonate AirPods, overwrite saved keys, or hijack the default
  microphone (#121).

### Thanks

Thanks to the security researcher who privately reported and reproduced
the unpaired Bluetooth device vulnerability (#121).

## [1.0.6] - 2026-12-09

- Map the AirPods Pro 2 (Lightning) AAP/UARP hardware model numbers `A2618`
  and `A2619` so units that report them expose Adaptive Audio, Conversation
  Awareness, and One-Bud ANC. On Pro 2 Lightning units reporting `A2698`,
  `A2699`, or `A2931`, the PipeWire microphone source has a one-time rename
  from `pods_input.a2698` to `pods_input.a2618` (#117) (#116, @swforlong).

### Thanks

Thanks to @swforlong for reporting and diagnosing the `A2618`/`A2619`
AirPods Pro 2 (Lightning) model mapping bug (#116).

## [1.0.5] - 2026-12-07

- Fall back to `ln -sfnT` when `mv -Tf` in uutils coreutils 0.12.0 on
  Ubuntu fails to replace an existing directory symlink. Web installer
  upgrades and health-check rollbacks work again (#113) (#112, @euxarist).
- Document BlueZ's stock `mpris-proxy` for double- and triple-press stem
  track skipping and update the GNOME Quick Settings note for AirPods Pro 3
  Off mode (#114).

### Thanks

Thanks to @euxarist for reporting and reproducing the uutils `mv` installer
update bug (#112).

## [1.0.4] - 2026-12-04

- Offer `Off` in listening modes on AirPods Pro 3. Automatically enable the AAP
  `ALLOW_OFF_OPTION` (`0x34`) switch before writing `Off` so users can turn noise
  control off without extra configuration (#109) (#107, @nocategory).

### Thanks

Thanks to @nocategory for reporting the missing Off listening mode on AirPods
Pro 3 (#107).

## [1.0.3] - 2026-12-03

- Track `flake.lock` and build the Nix package, overlay, and Home Manager
  module with the workspace's pinned Rust toolchain via `oxalica/rust-overlay`
  so `nix run`, `nix build`, and read-only flake consumers work out of the
  box (#105) (#104, @dastarruer).

### Thanks

Thanks to @dastarruer for reporting and diagnosing the Nix flake lockfile and
Rust toolchain issue (#104).

## [1.0.2] - 2026-12-02

- Keep install and uninstall cycles from adding blank lines to `~/.bashrc`
  and `~/.zshrc`. Build the cleaned text in memory during uninstall so a full
  or read-only `XDG_RUNTIME_DIR` cannot truncate either file (#98).
- Limit the installer and per-user setup BlueZ D-Bus probes to two seconds
  and disable service auto-start. Setup no longer stalls for 25 seconds on
  hosts without a running Bluetooth adapter (#101).
- Clarify how the hardened systemd user service runs on Ubuntu 24.04 when
  unprivileged user mounts are restricted (#96).
- Add `packaging/dependencies.sh list` to print the packages Pods needs on
  the current distribution. Expand packaging CI coverage and make the
  Bluetooth and dictation tests more reliable (#97, #99, #100, #102).

## [1.0.1] - 2026-12-02

- Start the systemd user service on hosts that restrict capabilities in
  unprivileged user namespaces, including Ubuntu 24.04 (#84) (#82, @timeteos).
- Keep the AirPods A2DP sink awake during microphone recording to preserve full
  microphone quality on hosts that drop uplink packets when A2DP is idle
  (#94) (#88, @aml360).
- Unblock SIGTERM, SIGINT, and SIGHUP at startup so `podsd` and `pods watch`
  stop cleanly under compositors that block those signals (#91).
- Preserve custom systemd units during home installation and removal (#48).
  Keep legacy links in bin directories outside the user's home (#75), and
  clean up Pods' PATH files on systems without diffutils (#77).
- Limit how long user setup waits for Omarchy shell replies so upgrades can
  finish when shell IPC stalls (#90).
- Allow the Home Manager module to evaluate with either desktop integration
  disabled (#45).
- Recover from missed microphone cycles to avoid cutting off the end of a
  dictation (#52). Wait for current audio card information before asking for
  audio after reconnecting (#47).
- Queue listening control changes and show refusals in GNOME Shell and Plasma
  (#38). In Plasma, keep pending Adaptive level changes through status
  refreshes and move the slider in 5% steps per wheel notch (#51, #72).
- Hide Ear detection in Omarchy when the AirPods model is unknown (#61).
  Improve contrast for low-battery percentages and show repeated refusals
  from the bar widget (#57, #56).

### Thanks

Thanks to @timeteos for reporting and diagnosing the restricted user-namespace
capability issue (#82), and to @aml360 for reporting and diagnosing microphone
uplink packet loss when A2DP is idle (#88).

## [1.0.0] - 2026-11-30

First public release of Pods for Linux. It provides AirPods battery and
listening controls, ear detection, and high-resolution microphone capture
alongside Bluetooth stereo playback, with integrations for Omarchy, GNOME
Shell, KDE Plasma, and system trays.
