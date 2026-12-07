---
type: reference
title: The pods status file, key by key
description: The exact wire format the panel parses, where the daemon publishes it, and what the panel reads when a key is missing
tags: [pods, ipc, schema]
status: stable
verified:
  - by: read from a running daemon against a connected AirPods Pro 3, then checked against crates/core/src/status.rs and crates/daemon/src/daemon/state_file.rs
    at: 2026-11-28
---

# Where it comes from

The daemon writes the whole status object, one line of compact JSON, to
`$XDG_STATE_HOME/pods/status.json` via a temporary file and atomic rename, so a
reader never sees a half-written file. Three properties of that path are
load-bearing for the panel:

- **State updates trigger writes.** The daemon writes an initial snapshot at
  startup and retries failed writes. `Hub::publish` drops a new `State` when
  it equals the last one. The file writer serialises each state it reads. An
  equal state triggers no new write, so the panel's settle timer rereads the
  file when its hold ends.
- **It removes the file on quit**, during daemon shutdown, so an absent state
  file is how a watcher learns the daemon stopped. Measured: `systemctl --user
  stop podsd` removes it.
- **It is created late.** The shell can start before the daemon; a `FileView`
  with `watchChanges: true` picks the file up when it appears, measured at
  under 6s, which is why the panel needs no startup ramp.

`pods status` and `pods-ctl status` read the status over the control socket
and print the object to standard output. The panel reads `status.json`. If
the file has `advert_intake`, the panel runs `pods set <key> <value>`.
Otherwise it sends the verbs below through `pods-ctl` or the configured
`ctlPath`.

# The keys the panel reads

Derived from `to_status_object` in `crates/core/src/status.rs` (every key and
its value), `Model::capabilities` and `Model::display_name` in
`crates/proto/src/model.rs`, `NoiseMode::codes` in `crates/proto/src/noise.rs`,
the `Incoming::Metadata` arm in `crates/core/src/link/reports.rs`, and
`parseStatus` in `Model.js` with `applyStatus` in `Service.qml` for the keys
the panel reads and its fallbacks. A model named below includes each of its
variants (Lightning, USB-C, wireless case).

| Key | Type | What the daemon writes | What the panel reads when the key is missing |
|---|---|---|---|
| `schema_version` | int | 1 | an error: the file carried no `schema_version` |
| `advert_intake` | string | `listening`, `paused` or `unavailable`, see [protocol 1](../docs/protocol-1.md) | an older daemon, which gets `pods-ctl` verbs instead of `pods set` |
| `connected` | bool | true exactly while the AAP control link is up, not whether the daemon runs | false |
| `device_name` | string | the name in the AirPods' AAP metadata packet, empty until it arrives | empty |
| `model_name` | string | the model's display name, empty for an unknown model; both AirPods 4 read `AirPods 4` | empty |
| `model_int` | int | numeric model code; 0 when the model is unknown (hides Ear detection) | 0 |
| `noise_mode` | int | 0 Off, 1 Noise Cancellation, 2 Transparency, 3 Adaptive; 0 before any mode is reported or set | -1, unknown |
| `adaptive_noise_level` | int | 0-100, 50 when the daemon starts; only meaningful while `noise_mode` is 3 | 0 |
| `conversational_awareness` | bool | the setting | false |
| `one_bud_anc_mode` | bool | the setting | false |
| `ear_detection_behavior` | int | 0 pause when one is out, 1 when both are out, 2 never | 0 |
| `lid_state` | int | 0 open, 1 closed, 2 unknown | 2 |
| `left`, `right` | object | always written, `{available, charging, in_ear, level}` | level -1, not charging, not in ear |
| `case` | object | always written, `{available, charging, level}`, no `in_ear` | level -1, not charging |
| `headset` | object | always written, same shape as `case`, the one battery of an AirPods Max | level -1, not charging |
| `is_pro_series` | bool | AirPods Pro, Pro 2 and Pro 3; the bar draws the Pro mark from it | false |
| `is_headset` | bool | AirPods Max and Max 2 | false |
| `supports_noise_off` | bool | whether the model supports Off listening mode (true on all models; `ALLOW_OFF_OPTION` 0x34 is unlocked automatically when Off is written) | true |
| `supports_noise_control` | bool | false on AirPods 1, 2, 3 and the plain 4, which have no modes at all; true on every other model, an unknown one included | true |
| `supports_adaptive` | bool | AirPods 4 with ANC, AirPods 5, Pro 2, Pro 3 and Max 2 | `is_pro_series` |
| `supports_conversational_awareness` | bool | the same five | `is_pro_series` |
| `supports_one_bud_anc` | bool | AirPods 4 with ANC, AirPods 5, Pro, Pro 2 and Pro 3 | `is_pro_series` |
| `mic` | string | the microphone's status word, see [protocol 1](../docs/protocol-1.md) | empty string |
| `mic_dictation` | string | the dictation status word, see [protocol 1](../docs/protocol-1.md) | empty |

A battery member whose `available` is not true reads the same as a missing one,
whatever its other fields hold.

The line arrives with **keys sorted alphabetically**, not in struct field order,
because `crates/core/src/status.rs` serializes a sorted map. Anything reading
the line positionally will be wrong.

The daemon writes more keys than the panel reads: the thirteen `*_total`
counters, `model_number`, `notifications_enabled`, `audio_server`,
`microphone` and every `mic_*` key except `mic_dictation`.
They are daemon telemetry, identity and settings, not panel data.

# Capability keys are additive, and absence is not false

The four `supports_*` capability keys landed on 2026-08-20 without moving
`schema_version`, the same way `is_headset` and `supports_noise_off` did before
them: a panel that reads none of them keeps working, and the version gate exists
for shape changes that would break a reader, not for new keys.

That makes absence meaningful. `Model.parseStatus` falls back to `is_pro_series`
for adaptive, Conversation Awareness and One-Bud ANC, and to true for
`supports_noise_control`, which is exactly the behaviour the panel had before,
wrong answers included: an AirPods Pro 1 is offered Adaptive and Conversation
Awareness it does not have, and an AirPods 4 with ANC is denied both. A parser
that treats a missing key as false instead would strip Adaptive from a Pro 2 on
any older daemon, which is the worse trade.

Not everything here was additive. Four AirPods Pro 3 codes that Apple never
published, `A3066` and `A3334` through `A3336`, were dropped the same day, so a
device reporting one of them now reads `Unknown` rather than Pro 3. `model_name`
for the noise-cancelling AirPods 4 also changed, from `AirPods 4 with ANC` to
`AirPods 4`, because the panel names the family and the capability keys say what
it can do. Apple's own retail name for that unit is longer, and it is not what
this field carries.

# Two shapes that bite

**`left`, `right`, `case` and `headset` are always present.** A member with no
reading carries `available: false`, `charging: false` and `level: 0`, so a level
of 0 alone does not mean an empty battery. `Model.parseStatus` checks
`available` first and reads such a member as unknown. In a valid document,
missing optional keys use their individual fallbacks. A parse failure returns
the default fields and an error.

**`connected` false does not mean nothing is known.** `connected` is the AAP
control link. The case's own BLE advert supplies its lid and charge even
when the buds are connected. With the link down, the daemon also reads
bud battery and ear state from the buds' adverts, and docked bud batteries
from the case's advert, which continues after the buds fall silent in a shut
case. Saved proximity keys identify the AirPods in the adverts BlueZ
delivers. `advert_intake` reports whether the BLE monitor is `listening`,
`paused` or `unavailable`. The daemon derives in-case evidence from the
transmitting pod's in-case flag. It also requires either a closed lid or
both buds reporting that they are charging. The Omarchy panel shows the
battery section when the daemon is reachable and the relevant level is
known (headset for a headset, otherwise any of left, right or case), and
it shows control sections when the daemon is reachable, `connected` is
true and the section's capability requirements are met.

# Control verbs

`noise:off`, `noise:anc`, `noise:transparency`, `noise:adaptive`,
`ear:one`, `ear:both`, `ear:off`, `ca:on`, `ca:off`, `onebud:on`,
`onebud:off`, `adaptive:N` for N in 0-100.

The daemon also offers `connect`, `disconnect` and `forget`, which ask BlueZ
over D-Bus. The panel does not use them: `omarchy bluetooth device` and the
stock Bluetooth panel already own that job.
