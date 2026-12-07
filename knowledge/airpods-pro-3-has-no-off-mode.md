---
type: reference
title: AirPods Pro 3 ignore Off until ALLOW_OFF_OPTION is enabled
description: The Off packet is ignored until 0x34 01 is written first, so the daemon writes it before Off and every model offers Off
tags: [airpods, aap, listening-mode]
status: stable
verified:
  - by: three consecutive noise:off attempts against a real AirPods Pro 3 with both pods in ear, with noise:transparency as the control
    at: 2026-08-16
  - by: 0x34 02 then 0x0D 01 as the negative control, then 0x34 01 followed at once by 0x0D 01, on a real AirPods Pro 3 (A3064) with both pods in ear; Off applied in 3 of 3 trials
    at: 2026-12-04
---

The file name and the 2026-08-16 sections below predate the 2026-12-04
update: Pro 3 does offer Off once `ALLOW_OFF_OPTION` is enabled. The name is
kept so links to it stay valid.

# The measurement

With both pods in ear and the C++ daemon of that date running:

```
start mode: 1
after noise:off attempt 1 -> mode 1
after noise:off attempt 2 -> mode 1
after noise:off attempt 3 -> mode 1
control: after noise:transparency -> mode 2
```

Three rejections, then the control applied immediately. That daemon's control
command exited 0 either way and `noise_control_changes_total` counted the
attempt, so nothing on its side reported the failure: the pods simply ignore
the packet.

macOS agrees. Its Sound menu on a Pro 3 lists Transparency, Adaptive and Noise
Cancellation, with no Off entry, while a Pro 2 has one.

# A second, separate rejection

Every listening-mode change is ignored while the pods are **out of the ears**,
whatever the mode. That is why an early test appeared to show the whole write
path broken: the pods were in the case. In-ear, every other mode applies within
about two seconds.

# Update (2026-12-04): `ALLOW_OFF_OPTION` (0x34) unlocks Off

On real AirPods Pro 3 (`A3064`) with both buds in ear:

- Sending `04 00 04 00 09 00 34 02 00 00 00` (`ALLOW_OFF_OPTION = disabled`)
  reproduces the 2026-08-16 behavior: `04 00 04 00 09 00 0d 01 00 00 00`
  (`NoiseMode::Off`) is silently ignored and the pods stay in Transparency.
- Sending `04 00 04 00 09 00 34 01 00 00 00` (`ALLOW_OFF_OPTION = enabled`)
  followed immediately (0 ms gap) by `04 00 04 00 09 00 0d 01 00 00 00`
  switches the pods to `Off` (`RX 09 00 0d 01 00 00 00`) in 3 of 3 trials.
- Pro 3 omits `0x34` from its 21-packet connect burst even after `0x34 01`
  was written.

# What the code does

Every noise-control model, including AirPods Pro 3, exports
`supports_noise_off: true` (`crates/proto/src/model.rs`). When a client writes
`NoiseMode::Off` and `ALLOW_OFF_OPTION` has not yet been confirmed enabled on
the current channel, `crates/core/src/link/commands.rs` prepends
`04 00 04 00 09 00 34 01 00 00 00` right before the `0x0D 01` frame. Except on
a headset, the daemon still refuses any mode change while no bud is in an ear.

The panel builds both its row list and its right-click cycle from
`Service.availableModes()`. Device knowledge stays in the daemon, where it can
be corrected for one model without touching the display. A daemon too old to
send the field is treated as supporting Off.
