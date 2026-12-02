// Run with: deno test --allow-read tests/model.test.js
// The QML JavaScript files have no exports, so the harness evaluates them directly.

Deno.test("Omarchy plugin model and contrast", () => {
  const source = Deno.readTextFileSync(new URL("../Model.js", import.meta.url))
  const Model = new Function(
    source + "; return { parseStatus, podFrom, defaultPod, noiseChange, earChange, switchChange, adaptiveChange, commandFor, refusalText, commandFailureText, advertHint, levelFraction, levelText, podMeta, elideError, availableModes, markVariant, earChoices, earChoiceIndex, earDetectionName, nextEarBehavior, isLow, lowestLevel, anyLow, micCue, barTooltip, noiseModeName, queueChange, holdChange, settleHolds, releaseHold, NOISE_OFF, NOISE_ANC, NOISE_TRANSPARENCY, NOISE_ADAPTIVE, LEVEL_UNKNOWN, NOISE_UNKNOWN, EAR_PAUSE_ONE_OUT, EAR_PAUSE_BOTH_OUT, EAR_DISABLED, LID_UNKNOWN, MAX_ERROR_CHARS, MAX_STATUS_BYTES }"
  )()
  const contrastSource = Deno.readTextFileSync(new URL("../Contrast.js", import.meta.url))
  const Contrast = new Function(contrastSource + "; return { inkAlpha, grayInk, compositeInk, contrastRatio, contrastGrounds, worstContrast, liftInk, huedInk, panelInks, barContrastGrounds, barInks, mixInk, QML_ROUNDING_MARGIN, SEPARATOR_ALPHA }")()

  let failures = 0

  function check(name, actual, expected) {
    const ok = JSON.stringify(actual) === JSON.stringify(expected)
    if (!ok) {
      failures++
      console.log("FAIL " + name + "\n  expected " + JSON.stringify(expected) + "\n  got      " + JSON.stringify(actual))
    }
  }

  // Byte for byte the line a running daemon wrote, counters and all, copied from the box.
  const live = '{"adaptive_level_changes_total":0,"adaptive_noise_level":50,"ca_changes_total":0,"case":{"available":true,"charging":false,"level":100},"connect_calls_total":0,"connect_failures_total":0,"connected":true,"conversational_awareness":true,"device_name":"Test’s AirPods Pro","disconnect_calls_total":0,"disconnect_failures_total":0,"ear_detection_behavior":0,"ear_detection_changes_total":0,"forget_calls_total":0,"is_pro_series":true,"left":{"available":true,"charging":false,"in_ear":false,"level":79},"lid_state":2,"model_int":11,"model_name":"AirPods Pro 3","model_number":"A3064","noise_control_changes_total":0,"noise_mode":1,"one_bud_anc_changes_total":0,"one_bud_anc_mode":true,"reconnect_attempts_total":0,"reconnect_failures_total":0,"reopen_calls_total":0,"right":{"available":true,"charging":true,"in_ear":false,"level":100},"schema_version":1,"supports_noise_off":false}'

  const good = Model.parseStatus(live)
  check("live line parses", good.ok, true)
  check("live modelName", good.modelName, "AirPods Pro 3")
  check("live deviceName keeps the daemon's apostrophe", good.deviceName, "Test’s AirPods Pro")
  check("live left level", good.left.level, 79)
  check("live case has no in_ear", good.caseBattery, { level: 100, charging: false })
  check("live supportsNoiseOff is honoured", good.supportsNoiseOff, false)
  check("live noiseMode", good.noiseMode, 1)

  const v1Line = Deno.readTextFileSync(new URL("../crates/core/tests/fixtures/status-v1.0.0.json", import.meta.url))
  const v1 = Model.parseStatus(v1Line)
  check("v1.0.0 line parses", v1.ok, true)
  check("v1.0.0 line has no error", v1.lastError, "")
  check("v1.0.0 schema", v1.schemaVersion, 1)
  check("v1.0.0 current daemon", v1.daemonCurrent, true)
  check("v1.0.0 advert intake", v1.advertIntake, "paused")
  check("v1.0.0 device name", v1.deviceName, "AirPods Pro")
  check("v1.0.0 case battery", v1.caseBattery, { level: 50, charging: false })
  check("v1.0.0 microphone", v1.mic, "idle")
  check("v1.0.0 dictation", v1.micDictation, "off")

  // The panel reads at most one byte past the cap, so a longer line means an oversized file.
  const huge = Model.parseStatus('{"schema_version":1,"pad":"' + "x".repeat(Model.MAX_STATUS_BYTES) + '"}')
  check("oversized line is refused", huge.ok, false)
  check("oversized line says why", huge.lastError, "The pods status file is too large to read")

  // A minimal line padded to an exact length in UTF-8 bytes.
  function lineOfBytes(bytes, padChar, padCharBytes) {
    const frame = '{"schema_version":1,"pad":""}'
    const count = (bytes - frame.length) / padCharBytes
    if (!Number.isInteger(count)) throw new Error("lineOfBytes: " + bytes + " bytes is not the frame plus whole pad characters")
    return frame.slice(0, -2) + padChar.repeat(count) + '"}'
  }
  check("a line of exactly the bound is read", Model.parseStatus(lineOfBytes(Model.MAX_STATUS_BYTES, "x", 1)).ok, true)
  check("one byte over the bound is refused", Model.parseStatus(lineOfBytes(Model.MAX_STATUS_BYTES + 1, "x", 1)).lastError,
    "The pods status file is too large to read")
  // head counts bytes, so a line of two byte characters is over the bound at half the characters.
  check("a line of two byte characters over the bound is refused",
    Model.parseStatus(lineOfBytes(Model.MAX_STATUS_BYTES + 3, "é", 2)).lastError,
    "The pods status file is too large to read")
  // U+2019 is three bytes and U+1D11E four, the second written as a surrogate pair.
  check("a line of three byte characters under the bound is read",
    Model.parseStatus(lineOfBytes(Model.MAX_STATUS_BYTES - 2, "\u2019", 3)).ok, true)
  check("a line of three byte characters over the bound is refused",
    Model.parseStatus(lineOfBytes(Model.MAX_STATUS_BYTES + 1, "\u2019", 3)).lastError,
    "The pods status file is too large to read")
  check("a line of four byte characters under the bound is read",
    Model.parseStatus(lineOfBytes(Model.MAX_STATUS_BYTES - 3, "\u{1D11E}", 4)).ok, true)
  check("a line of four byte characters over the bound is refused",
    Model.parseStatus(lineOfBytes(Model.MAX_STATUS_BYTES + 1, "\u{1D11E}", 4)).lastError,
    "The pods status file is too large to read")
  // The reader keeps one byte past the bound, and Qt decodes the cut character as U+FFFD, as TextDecoder does.
  const cutRead = new TextDecoder().decode(
    new TextEncoder().encode(lineOfBytes(Model.MAX_STATUS_BYTES + 4, "\u2019", 3)).slice(0, Model.MAX_STATUS_BYTES + 1))
  check("the cut read ends inside a character", cutRead.endsWith("\uFFFD"), true)
  check("a read cut inside a three byte character is refused", Model.parseStatus(cutRead).lastError,
    "The pods status file is too large to read")
  check("a line cut in the middle is an error and not a crash", Model.parseStatus(live.slice(0, live.length / 2)).lastError,
    "Could not read the pods status file")

  // A line without left, right and case reads as default pods; the daemon itself always sends left, right, case and headset.
  const fresh = Model.parseStatus('{"connected":false,"noise_mode":-1,"schema_version":1}')
  check("fresh line parses", fresh.ok, true)
  check("fresh left is the default pod", fresh.left, Model.defaultPod())
  check("fresh case is unknown", fresh.caseBattery.level, Model.LEVEL_UNKNOWN)
  check("supports_noise_off absent means the model has Off", fresh.supportsNoiseOff, true)

  // available:false means the daemon holds no reading for the pod, so no flag survives.
  const gone = Model.podFrom({ available: false, level: 82, charging: true, in_ear: true })
  check("unavailable pod reports no level", gone.level, Model.LEVEL_UNKNOWN)
  check("unavailable pod reports no charging", gone.charging, false)
  check("unavailable pod reports no in_ear", gone.inEar, false)
  check("unavailable pod shows no meta", Model.podMeta(gone), "")

  // Every failure path returns the full default shape rather than throwing.
  const empty = Model.parseStatus("")
  check("empty input is not ok", empty.ok, false)
  check("empty input names the failure", empty.lastError !== "", true)
  check("empty input still has a left pod", empty.left, Model.defaultPod())

  const garbage = Model.parseStatus("not json at all")
  check("garbage is not ok", garbage.ok, false)
  check("garbage is not schemaTooNew", garbage.schemaTooNew, false)

  const noVersion = Model.parseStatus('{"connected":true}')
  check("a line with no schema_version is not ok", noVersion.ok, false)

  const tooNew = Model.parseStatus('{"schema_version":2,"connected":true}')
  check("a newer schema is not ok", tooNew.ok, false)
  check("a newer schema is flagged", tooNew.schemaTooNew, true)
  check("a newer schema reports both versions", tooNew.lastError, "pods speaks status schema 2, this panel reads 1")

  check("null parses to the default shape", Model.parseStatus("null").ok, false)

  // Each change is what `pods set` takes and the pods-ctl verb for the same thing.
  for (const [mode, value] of [[Model.NOISE_OFF, "off"], [Model.NOISE_ANC, "anc"],
    [Model.NOISE_TRANSPARENCY, "transparency"], [Model.NOISE_ADAPTIVE, "adaptive"]]) {
    check("noiseChange " + value, Model.noiseChange(mode), { key: "noise", value: value, verb: "noise:" + value })
  }
  check("noiseChange of an unknown mode is null", Model.noiseChange(Model.NOISE_UNKNOWN), null)
  check("noiseChange past the end is null", Model.noiseChange(4), null)
  for (const [behavior, value] of [[Model.EAR_PAUSE_ONE_OUT, "one"], [Model.EAR_PAUSE_BOTH_OUT, "both"], [Model.EAR_DISABLED, "off"]]) {
    check("earChange " + value, Model.earChange(behavior), { key: "ear_detection", value: value, verb: "ear:" + value })
  }
  check("earChange below the start is null", Model.earChange(-1), null)
  check("earChange past the end is null", Model.earChange(3), null)
  check("switchChange conversational_awareness on", Model.switchChange("conversational_awareness", true),
    { key: "conversational_awareness", value: "true", verb: "ca:on" })
  check("switchChange conversational_awareness off", Model.switchChange("conversational_awareness", false),
    { key: "conversational_awareness", value: "false", verb: "ca:off" })
  check("switchChange one_bud_anc on", Model.switchChange("one_bud_anc", true), { key: "one_bud_anc", value: "true", verb: "onebud:on" })
  check("switchChange one_bud_anc off", Model.switchChange("one_bud_anc", false), { key: "one_bud_anc", value: "false", verb: "onebud:off" })
  check("switchChange of a key that is not a switch is null", Model.switchChange("noise", true), null)
  check("adaptiveChange 40", Model.adaptiveChange(40), { key: "adaptive_level", value: "40", verb: "adaptive:40" })
  check("adaptiveChange 0", Model.adaptiveChange(0), { key: "adaptive_level", value: "0", verb: "adaptive:0" })

  // What the released plugin sends to pods-ctl, one row per control and value.
  const releasedVerbs = ["noise:off", "noise:anc", "noise:transparency", "noise:adaptive", "ear:one", "ear:both", "ear:off",
    "ca:on", "ca:off", "onebud:on", "onebud:off", "adaptive:0", "adaptive:40", "adaptive:100"]
  const everyChange = [0, 1, 2, 3].map(Model.noiseChange).concat([0, 1, 2].map(Model.earChange), [
    Model.switchChange("conversational_awareness", true), Model.switchChange("conversational_awareness", false),
    Model.switchChange("one_bud_anc", true), Model.switchChange("one_bud_anc", false),
    Model.adaptiveChange(0), Model.adaptiveChange(40), Model.adaptiveChange(100)])
  check("every_old_verb_is_the_verb_the_released_plugin_sends", everyChange.map(function (change) { return change && change.verb }), releasedVerbs)

  // The released plugin runs [ctlPath or "pods-ctl", verb]; a current daemon takes `pods set`.
  const anc = Model.noiseChange(Model.NOISE_ANC)
  check("commandFor an old daemon", Model.commandFor(false, "", anc), ["pods-ctl", "noise:anc"])
  check("commandFor an old daemon with a ctlPath", Model.commandFor(false, "/opt/pods/pods-ctl", anc), ["/opt/pods/pods-ctl", "noise:anc"])
  check("commandFor a current daemon", Model.commandFor(true, "", anc), ["pods", "set", "noise", "anc"])
  check("commandFor a current daemon ignores the ctlPath", Model.commandFor(true, "/opt/pods/pods-ctl", anc), ["pods", "set", "noise", "anc"])

  // pods set prints the refusal as one sentence, then for a bad value a line of the values it takes.
  check("refusalText drops the Values line", Model.refusalText("That setting does not take this value.\nValues: off, anc, transparency, adaptive, cycle\n"),
    "That setting does not take this value.")
  check("refusalText of one sentence", Model.refusalText("The AirPods are not connected.\n"), "The AirPods are not connected.")
  check("refusalText of a long first line fits the row", Model.refusalText("x ".repeat(200) + "\nValues: a").length <= Model.MAX_ERROR_CHARS, true)
  check("refusalText copes with nothing", Model.refusalText(null), "")

  // Only the current daemon writes this key, so a document without it is the old daemon's.
  check("daemonCurrent of the line from the box", good.daemonCurrent, false)
  check("daemonCurrent of a line with advert_intake", Model.parseStatus('{"advert_intake":"paused","connected":false,"schema_version":1}').daemonCurrent, true)
  check("daemonCurrent of a file that does not parse", Model.parseStatus("").daemonCurrent, false)

  // Meter and label edges.
  check("an unknown level draws an empty track", Model.levelFraction(Model.LEVEL_UNKNOWN), 0)
  check("a level above 100 is clamped", Model.levelFraction(140), 1)
  check("a negative level is clamped", Model.levelFraction(-5), 0)
  check("an unknown level reads as dashes", Model.levelText(Model.LEVEL_UNKNOWN), "--")

  // Errors are elided to one line rather than dumped.
  const long = Model.elideError("x\n\n   y".repeat(60))
  check("an elided error is one line", long.indexOf("\n"), -1)
  check("an elided error fits the row", long.length <= Model.MAX_ERROR_CHARS, true)
  check("elideError copes with nothing", Model.elideError(null), "")
  const connectError = "Could not connect to the pods daemon at /run/user/1000/pods.sock (is it running?)"
  check("exit 69 names a stopped daemon despite different stderr",
    Model.commandFailureText(69, true, "Changed client wording"), "Pods is not running")
  check("exit 69 also names a stopped daemon for pods-ctl",
    Model.commandFailureText(69, false, ""), "Pods is not running")
  check("the daemon diagnostic is ordinary stderr on exit 1",
    Model.commandFailureText(1, false, connectError + "\n"), connectError)
  check("other set failures display only the refusal",
    Model.commandFailureText(1, true, "Refused\nValues: off"), "Refused")
  check("other ctl failures keep the elided error",
    Model.commandFailureText(1, false, "Refused\nTry again"), "Refused Try again")
  check("a set failure with no stderr names the refusal",
    Model.commandFailureText(1, true, ""), "pods refused the change")
  check("a ctl failure with no stderr names the rejection",
    Model.commandFailureText(1, false, ""), "pods-ctl rejected the command")

  // A Max sends one battery under "headset" and no pods at all, so the panel needs the flag to pick a shape.
  const max = Model.parseStatus('{"connected":true,"device_name":"AirPods Max","headset":{"available":true,"charging":false,"level":100},"is_headset":true,"model_name":"AirPods Max","noise_mode":1,"schema_version":1}')
  check("max line parses", max.ok, true)
  check("max is flagged a headset", max.isHeadset, true)
  check("max headset level", max.headset, { level: 100, charging: false })
  check("max has no pods", max.left.level, Model.LEVEL_UNKNOWN)
  check("max has no case", max.caseBattery.level, Model.LEVEL_UNKNOWN)

  // Between connect and the first battery packet the daemon sends the flag with no headset object at all.
  const maxFresh = Model.parseStatus('{"connected":true,"is_headset":true,"noise_mode":1,"schema_version":1}')
  check("max before any battery packet is still a headset", maxFresh.isHeadset, true)
  check("max before any battery packet has no level", maxFresh.headset.level, Model.LEVEL_UNKNOWN)

  // A daemon too old to send is_headset must keep drawing the pod rows rather than an empty headset row.
  check("no is_headset key means earbuds", good.isHeadset, false)
  check("no headset key is unknown, not zero", good.headset.level, Model.LEVEL_UNKNOWN)

  // The capability keys, which are what stops the panel offering a control the hardware ignores.
  const ap4 = Model.parseStatus('{"connected":true,"is_headset":false,"is_pro_series":false,"model_name":"AirPods 4","noise_mode":-1,"schema_version":1,"supports_adaptive":false,"supports_conversational_awareness":false,"supports_noise_control":false,"supports_noise_off":true,"supports_one_bud_anc":false}')
  check("plain AirPods 4 has no listening modes", ap4.supportsNoiseControl, false)
  check("plain AirPods 4 has no adaptive", ap4.supportsAdaptive, false)

  const ap4anc = Model.parseStatus('{"connected":true,"is_headset":false,"is_pro_series":false,"model_name":"AirPods 4","noise_mode":1,"schema_version":1,"supports_adaptive":true,"supports_conversational_awareness":true,"supports_noise_control":true,"supports_noise_off":true,"supports_one_bud_anc":true}')
  check("AirPods 4 with ANC hardware gets adaptive despite not being Pro", ap4anc.supportsAdaptive, true)
  check("AirPods 4 with ANC hardware gets conversation awareness", ap4anc.supportsConversationalAwareness, true)
  check("AirPods 4 with ANC hardware gets one-bud ANC", ap4anc.supportsOneBudANC, true)

  const max2 = Model.parseStatus('{"connected":true,"is_headset":true,"is_pro_series":false,"model_name":"AirPods Max 2","noise_mode":1,"schema_version":1,"supports_adaptive":true,"supports_conversational_awareness":true,"supports_noise_control":true,"supports_noise_off":true,"supports_one_bud_anc":false}')
  check("Max 2 has adaptive", max2.supportsAdaptive, true)
  check("Max 2 has no second bud to keep ANC on", max2.supportsOneBudANC, false)

  // A daemon older than the capability keys falls back to the Pro flag, which is what it used to gate on.
  check("older daemon, Pro device, keeps adaptive", good.supportsAdaptive, true)
  check("older daemon, Pro device, keeps one-bud ANC", good.supportsOneBudANC, true)
  check("older daemon assumes listening modes exist", good.supportsNoiseControl, true)
  const oldPlain = Model.parseStatus('{"connected":true,"is_pro_series":false,"noise_mode":1,"schema_version":1}')
  check("older daemon, non-Pro device, hides adaptive", oldPlain.supportsAdaptive, false)
  check("a false capability key is not treated as absent", ap4.supportsNoiseControl, false)

  // An AirPods Pro 1 is the case the capability keys exist for: Pro, and no Adaptive.
  const pro1 = Model.parseStatus('{"connected":true,"is_headset":false,"is_pro_series":true,"model_name":"AirPods Pro","noise_mode":1,"schema_version":1,"supports_adaptive":false,"supports_conversational_awareness":false,"supports_noise_control":true,"supports_noise_off":true,"supports_one_bud_anc":true}')
  check("a Pro with an explicit false keeps the key, not the Pro flag", pro1.supportsAdaptive, false)
  check("the same Pro still gets conversation awareness taken away", pro1.supportsConversationalAwareness, false)

  // Three booleans rather than a status object, the shape Service.qml calls it with.
  function modesFor(status) {
    return Model.availableModes(status.supportsNoiseControl, status.supportsNoiseOff, status.supportsAdaptive)
  }
  check("no listening modes at all on a plain AirPods 4", modesFor(ap4), [])
  check("a Pro 1 gets Off, Transparency and ANC but no Adaptive", modesFor(pro1),
    [Model.NOISE_OFF, Model.NOISE_TRANSPARENCY, Model.NOISE_ANC])
  check("a Pro 3 loses Off and keeps Adaptive", modesFor(good),
    [Model.NOISE_TRANSPARENCY, Model.NOISE_ADAPTIVE, Model.NOISE_ANC])
  check("a Max 2 gets all four", modesFor(max2),
    [Model.NOISE_OFF, Model.NOISE_TRANSPARENCY, Model.NOISE_ADAPTIVE, Model.NOISE_ANC])

  // The mark of each family: a headset is the Max whatever else it reports, then the Pro, then the buds.
  check("markVariant of neither flag", Model.markVariant(false, false), "buds")
  check("markVariant of a Pro", Model.markVariant(false, true), "pro")
  check("markVariant of a headset", Model.markVariant(true, false), "max")
  check("markVariant of both flags", Model.markVariant(true, true), "max")

  // The line the C++ 1.3.6 daemon wrote with nothing connected, then the same line with the flag it sets for a Pro or a Max.
  const oldLine = Deno.readTextFileSync(new URL("../crates/core/tests/fixtures/status-disconnected.json", import.meta.url))
  function oldDocument(flags) {
    return Model.parseStatus(JSON.stringify(Object.assign(JSON.parse(oldLine), flags)))
  }
  for (const [name, status, mark] of [
    ["nothing connected", oldDocument({}), "buds"],
    ["a Pro", oldDocument({ is_pro_series: true }), "pro"],
    ["a Max", oldDocument({ is_headset: true }), "max"],
    ["the line from the box, older than is_headset", good, "pro"],
  ]) {
    check("a_document_of_the_old_daemon_gives_the_mark_it_gave: " + name, Model.markVariant(status.isHeadset, status.isProSeries), mark)
  }
  check("a document of the old daemon is not current", oldDocument({}).daemonCurrent, false)
  check("an_old_document_keeps_the_ordinary_guidance", Model.advertHint(oldDocument({})), false)

  // The pods away and the daemon holding their keys, then with the link up and from a daemon too old to say.
  function intakeDocument(word, connected) {
    return Model.parseStatus(JSON.stringify({ advert_intake: word, connected: connected, schema_version: 1 }))
  }
  check("advertHint while listening", Model.advertHint(intakeDocument("listening", false)), false)
  check("advertHint while paused", Model.advertHint(intakeDocument("paused", false)), false)
  check("advertHint while unavailable", Model.advertHint(intakeDocument("unavailable", false)), true)
  check("advertHint with the pods connected", Model.advertHint(intakeDocument("unavailable", true)), false)
  check("advertHint of a word this panel does not know", Model.advertHint(intakeDocument("deaf", false)), false)
  check("advertHint of a file that does not parse", Model.advertHint(Model.parseStatus("")), false)
  check("a_document_without_the_new_keys_hides_their_rows: advertIntake", good.advertIntake, "")
  check("a_document_without_the_new_keys_hides_their_rows: no hint", Model.advertHint(good), false)

  // Omarchy 4.5.0-3 colors.toml roles in order: background, foreground, accent, urgent.
  const stockThemes = JSON.parse(Deno.readTextFileSync(new URL("stock-theme-colors.json", import.meta.url)))
  check("all stock themes are in the fixture", Object.keys(stockThemes).length, 23)

  // Sample input: "#1a1b26".
  function rgb(hex, a = 1) {
    return {r: parseInt(hex.slice(1, 3), 16) / 255, g: parseInt(hex.slice(3, 5), 16) / 255, b: parseInt(hex.slice(5, 7), 16) / 255, a}
  }

  const { inkAlpha, grayInk, compositeInk, contrastRatio, contrastGrounds, worstContrast, liftInk, huedInk, panelInks, barContrastGrounds, barInks, mixInk, QML_ROUNDING_MARGIN, SEPARATOR_ALPHA } = Contrast
  const contrastTable = Deno.args.includes("--contrast-table")
  const panelRows = []
  const barRows = []
  const dimOpacity = 0.6
  const popupAlphas = [1, 0.75, 0.45]
  const dimmedRoles = ["quiet", "quietHero"]
  let unchanged = 0
  let attainable = 0
  let limited = 0

  check("black and white are 21:1", contrastRatio(grayInk(0), grayInk(1)), 21)
  check("clear backgrounds can match intermediate ink", worstContrast(grayInk(0.5), [grayInk(0), grayInk(1)]), 1)
  check("grey urgent ink falls back to foreground", huedInk(grayInk(0.5), grayInk(0)), grayInk(0))
  check("coloured urgent ink keeps its role", huedInk(rgb("#f7768e"), grayInk(0)), rgb("#f7768e"))

  const byteSteps = 255
  function onScreen(value) {
    return Math.round(value * byteSteps) / byteSteps
  }

  // The output surface stores 8 bits a channel, so the drawn pixel and its ground are both rounded.
  function drawnContrast(ink, grounds) {
    let least = Infinity
    for (const exact of grounds) {
      const ground = { r: onScreen(exact.r), g: onScreen(exact.g), b: onScreen(exact.b), a: 1 }
      const painted = compositeInk(ink, ground)
      least = Math.min(least, contrastRatio({ r: onScreen(painted.r), g: onScreen(painted.g), b: onScreen(painted.b), a: 1 }, ground))
    }
    return least
  }

  const minimalLift = 0.95
  function sameHue(first, second) {
    return first.r === second.r && first.g === second.g && first.b === second.b
  }

  function measure(label, before, after, grounds, floor, maxAlpha = 1, dimmed = false) {
    const start = worstContrast(before, grounds)
    const finish = worstContrast(after, grounds)
    const black = inkAlpha(grayInk(0), maxAlpha)
    const white = inkAlpha(grayInk(1), maxAlpha)
    const best = worstContrast(black, grounds) >= worstContrast(white, grounds) ? black : white
    if (worstContrast(best, grounds) >= floor + QML_ROUNDING_MARGIN) {
      attainable++
      check(label + " reaches " + floor, finish >= floor, true)
      check(label + " still reaches " + floor + " once drawn", drawnContrast(after, grounds) >= floor, true)
      if (start >= floor + QML_ROUNDING_MARGIN)
        check(label + " keeps an ink that already passes", after, inkAlpha(before, Math.min(before.a, maxAlpha)))
      else
        check(label + " moves no further than the floor needs",
          worstContrast(mixInk(before, after, minimalLift), grounds) < floor + QML_ROUNDING_MARGIN, true)
      // liftInk prefers the start alpha, then the start hue; dimInk only ever changes alpha.
      const clipped = inkAlpha(before, Math.min(before.a, maxAlpha))
      if (dimmed)
        check(label + " keeps its hue while it dims", sameHue(after, before), true)
      else if (worstContrast(inkAlpha(best, clipped.a), grounds) >= floor + QML_ROUNDING_MARGIN)
        check(label + " keeps its start alpha", after.a, clipped.a)
      else if (worstContrast(inkAlpha(clipped, maxAlpha), grounds) >= floor + QML_ROUNDING_MARGIN)
        check(label + " keeps its start hue", sameHue(after, clipped), true)
    } else {
      limited++
      check(label + " uses the best attainable extreme", after, best)
    }
    return start.toFixed(2) + " / " + finish.toFixed(2) + (finish < floor ? "*" : "")
  }

  for (const [name, [backgroundHex, foregroundHex, accentHex, urgentHex]] of Object.entries(stockThemes)) {
    const background = rgb(backgroundHex)
    const foreground = rgb(foregroundHex)
    const accent = huedInk(rgb(accentHex), foreground)
    const urgent = huedInk(rgb(urgentHex), foreground)
    for (const alpha of popupAlphas) {
      const popup = inkAlpha(background, alpha)
      const grounds = contrastGrounds(popup, 1)
      const focusFill = inkAlpha(foreground, 0.08)
      const rowGrounds = grounds.concat(grounds.map(ground => compositeInk(focusFill, ground)))
      const track = inkAlpha(foreground, 0.18)
      const offFill = inkAlpha(foreground, 0.04)
      const palette = {
        foreground, background: popup, accent, urgent, focusFill, track, offFill, onFill: track,
        focus: inkAlpha(foreground, 0.25),
        toggleOff: inkAlpha(foreground, 0.4),
        toggleOn: foreground
      }
      const inks = panelInks(palette, dimOpacity)
      const inkChecks = {
        text: [foreground, rowGrounds, 4.5],
        quiet: [inkAlpha(inks.text, inks.text.a * dimOpacity), rowGrounds, 4.5],
        error: [urgent, grounds, 4.5],
        hero: [foreground, rowGrounds, 3],
        quietHero: [inkAlpha(inks.hero, inks.hero.a * dimOpacity), rowGrounds, 3],
        meterFill: [foreground, grounds, 3],
        lowBattery: [urgent, grounds, 3],
        meterTrack: [track, grounds, 3],
        sliderTrack: [track, rowGrounds, 3, 0.99],
        sliderFill: [foreground, rowGrounds, 4.5],
        toggleOff: [palette.toggleOff, rowGrounds, 3],
        toggleOn: [foreground, rowGrounds, 3],
        toggleOffKnob: [foreground, rowGrounds.map(ground => compositeInk(offFill, ground)), 3],
        toggleOnKnob: [accent, rowGrounds.map(ground => compositeInk(track, ground)), 3],
        separator: [inkAlpha(foreground, SEPARATOR_ALPHA), grounds, 3],
        focus: [palette.focus, rowGrounds, 3],
        glyph: [foreground, rowGrounds, 3]
      }
      const ratios = Object.entries(inkChecks).map(([role, [before, ground, floor, maxAlpha]]) => {
        const label = name + " " + alpha + " " + role
        return measure(label, before, inks[role], ground, floor, maxAlpha, dimmedRoles.includes(role))
      })
      if (worstContrast(foreground, rowGrounds) >= 4.5 + QML_ROUNDING_MARGIN) {
        unchanged++
        check(name + " " + alpha + " keeps passing foreground", inks.text, foreground)
      }
      check(name + " " + alpha + " quiet text is no louder than primary",
        worstContrast(inks.quiet, rowGrounds) <= worstContrast(inks.text, rowGrounds) + 1e-9, true)
      check(name + " " + alpha + " phrase fade reaches the attainable text floor",
        worstContrast(inkAlpha(inks.quiet, inks.quiet.a * inks.phraseOpacity), rowGrounds)
          + 1e-9 >= Math.min(4.5, worstContrast(inks.quiet, rowGrounds)), true)
      check(name + " " + alpha + " track remains translucent", inks.sliderTrack.a < 1, true)
      panelRows.push([name, alpha, ...ratios].join(" | "))
    }

    const barCases = [
      ["opaque", foreground, true], ["glassy", foreground, true], ["glassy", foreground, false],
      ["none", foreground, true], ["none", background, true]
    ]
    const barRatios = []
    for (const [mode, base, blurred] of barCases) {
      const grounds = barContrastGrounds(base, background, foreground, background, mode, blurred)
      const marks = barInks(base, background, foreground, background, mode, blurred, dimOpacity, urgent)
      check(name + " " + mode + " low bar mark meets 3:1", worstContrast(marks.urgent, grounds) + 1e-9 >= Math.min(3, worstContrast(grayInk(0), grounds), worstContrast(grayInk(1), grounds)), true)
      check(name + " " + mode + " no urgent role falls back to the mark", barInks(base, background, foreground, background, mode, blurred, dimOpacity).urgent, marks.mark)
      barRatios.push(
        measure(name + " " + mode + " bar mark", base, marks.mark, grounds, 3),
        measure(name + " " + mode + " quiet bar mark", inkAlpha(marks.mark, marks.mark.a * dimOpacity), marks.quiet, grounds, 3, 1, true))
    }
    barRows.push([name, ...barRatios].join(" | "))
  }

  // Grounds written out by hand, so a wrong constant or a swapped branch in barContrastGrounds goes red.
  const tokyoBar = rgb("#1a1b26")
  check("an opaque bar is its own colour over any backdrop",
    barContrastGrounds(rgb("#a9b1d6"), tokyoBar, rgb("#a9b1d6"), tokyoBar, "opaque", true), [tokyoBar, tokyoBar])
  check("a blurred glassy bar is 35% over black and over a 75% grey",
    barContrastGrounds(grayInk(1), grayInk(1), grayInk(1), grayInk(0), "glassy", true), [grayInk(0.35), grayInk(0.35 + 0.65 * 0.75)])
  check("an unblurred glassy bar is 35% over black and over white",
    barContrastGrounds(grayInk(1), grayInk(1), grayInk(1), grayInk(0), "glassy", false), [grayInk(0.35), grayInk(1)])
  check("a translucent bar under 35% keeps its own alpha",
    barContrastGrounds(grayInk(1), inkAlpha(grayInk(1), 0.2), grayInk(1), grayInk(0), "glassy", false), [grayInk(0.2), grayInk(1)])
  // Black text on a white theme crosses over where both inks meet the grey at the same ratio.
  const crossoverLuminance = Math.sqrt(0.05 * 1.05) - 0.05
  const crossoverGray = 1.055 * Math.pow(crossoverLuminance, 1 / 2.4) - 0.055
  const clearDark = barContrastGrounds(grayInk(0), grayInk(1), grayInk(0), grayInk(1), "none", true)
  check("a clear bar with dark ink sits between the crossover grey and white", clearDark.length === 2 && Math.abs(clearDark[0].r - crossoverGray) < 1e-9 && clearDark[1].r === 1, true)
  const clearLight = barContrastGrounds(grayInk(1), grayInk(1), grayInk(0), grayInk(1), "none", true)
  check("a clear bar with light ink sits between black and the crossover grey", clearLight.length === 2 && clearLight[0].r === 0 && Math.abs(clearLight[1].r - crossoverGray) < 1e-9, true)

  const whiteAt45 = contrastGrounds(inkAlpha(grayInk(1), 0.45), 1)
  check("White at 0.45 reaches only 4.41:1 even with black ink", worstContrast(grayInk(0), whiteAt45).toFixed(2), "4.41")
  check("White at 0.45 chooses black as the best attainable extreme", liftInk(grayInk(0.3), whiteAt45, 4.5), grayInk(0))
  check("stock matrix exercises colors that already pass", unchanged > 0, true)
  check("stock matrix exercises opacity limits", limited > 0, true)
  console.log("contrast: " + attainable + " floor checks, " + limited + " best-attainable checks, " + unchanged + " unchanged primary inks")

  if (contrastTable) {
    console.log("<!-- panel -->")
    console.log(panelRows.join("\n"))
    console.log("<!-- bar -->")
    console.log(barRows.join("\n"))
  }

  // A headset offers two ear choices; both pause settings read as the one pause choice.
  const ONE = Model.EAR_PAUSE_ONE_OUT, BOTH = Model.EAR_PAUSE_BOTH_OUT, OFF = Model.EAR_DISABLED
  check("bud ear labels", Model.earChoices(false).map(c => c.label), ["Pause when one is out", "Pause when both are out", "Never pause"])
  check("headset ear labels", Model.earChoices(true).map(c => c.label), ["Pause when removed", "Never pause"])
  check("headset choices set one and off", Model.earChoices(true).map(c => Model.earChange(c.sets).value), ["one", "off"])
  check("bud ear names", [ONE, BOTH, OFF].map(b => Model.earDetectionName(b, false)),
    ["Pause when one is out", "Pause when both are out", "Never pause"])
  check("headset ear names", [ONE, BOTH, OFF].map(b => Model.earDetectionName(b, true)),
    ["Pause when removed", "Pause when removed", "Never pause"])
  check("headset choice index", [ONE, BOTH, OFF].map(b => Model.earChoiceIndex(b, true)), [0, 0, 1])
  check("an unknown behaviour has no name", Model.earDetectionName(7, false), "Unknown")
  check("buds cycle through three", [ONE, BOTH, OFF].map(b => Model.nextEarBehavior(b, false)), [BOTH, OFF, ONE])
  check("a headset cycles through two", [ONE, BOTH, OFF].map(b => Model.nextEarBehavior(b, true)), [OFF, OFF, ONE])
  check("an unknown behaviour cycles to the first choice", Model.nextEarBehavior(7, true), ONE)

  // Low means a worn cell at 20 or less and not charging; the case and unknown levels never count.
  const pod = (level, charging) => ({ level: level, charging: charging, inEar: false })
  const unknown = pod(Model.LEVEL_UNKNOWN, false)
  check("20 and not charging is low", Model.isLow(pod(20, false)), true)
  check("21 is not low", Model.isLow(pod(21, false)), false)
  check("charging is never low", Model.isLow(pod(5, true)), false)
  check("unknown is never low", Model.isLow(unknown), false)
  check("lowest of both buds", Model.lowestLevel(false, pod(65, false), pod(82, true), unknown), 65)
  check("one bud heard", Model.lowestLevel(false, unknown, pod(40, false), unknown), 40)
  check("nothing heard", Model.lowestLevel(false, unknown, unknown, pod(90, false)), Model.LEVEL_UNKNOWN)
  check("a headset reads its own cell", Model.lowestLevel(true, pod(10, false), unknown, pod(88, false)), 88)
  check("a low bud", Model.anyLow(false, pod(65, false), pod(18, false), unknown), true)
  check("a low charging bud", Model.anyLow(false, pod(65, false), pod(18, true), unknown), false)
  check("a headset ignores stale pods", Model.anyLow(true, pod(5, false), unknown, pod(60, false)), false)

  // The microphone cue shows only while audio leaves the AirPods.
  check("idle mic says nothing", Model.micCue("idle", "armed"), "")
  check("a lingering live uplink says nothing", Model.micCue("live", "off"), "")
  check("recording shows the cue", Model.micCue("recording", "off"), "Microphone in use")
  check("dictation outranks recording", Model.micCue("recording", "streaming"), "Dictating")
  check("an older daemon says nothing", Model.micCue("", ""), "")
  const micLine = Model.parseStatus('{"schema_version":1,"connected":true,"mic":"recording","mic_dictation":"streaming"}')
  check("mic parses", [micLine.mic, micLine.micDictation], ["recording", "streaming"])
  const micOld = Model.parseStatus('{"schema_version":1,"connected":true,"mic":7}')
  check("a mic that is not a word reads empty", [micOld.mic, micOld.micDictation], ["", ""])

  // The bar tooltip names the device, the worn levels and the mode.
  const tip = overrides => Model.barTooltip(Object.assign({
    daemonReachable: true, connected: true, hasBattery: true, name: "AirPods Pro 2", isHeadset: false,
    left: pod(65, false), right: pod(82, false), headset: unknown, hasNoiseControl: true, noiseMode: Model.NOISE_ADAPTIVE
  }, overrides))
  check("tooltip connected", tip({}), "AirPods Pro 2 · L 65% R 82% · Adaptive")
  check("tooltip daemon down", tip({ daemonReachable: false }), "Pods is not running")
  check("tooltip nothing heard", tip({ connected: false, hasBattery: false }), "Not connected")
  check("tooltip away", tip({ connected: false, right: unknown }), "AirPods Pro 2 · L 65% · Not connected")
  check("tooltip headset", tip({ name: "AirPods Max", isHeadset: true, headset: pod(88, false), noiseMode: Model.NOISE_ANC }),
    "AirPods Max · 88% · Noise Cancellation")
  check("tooltip plain buds", tip({ name: "", hasNoiseControl: false }), "AirPods · L 65% R 82%")
  check("tooltip before a battery packet", tip({ left: unknown, right: unknown, noiseMode: Model.NOISE_UNKNOWN }), "AirPods Pro 2")
  // A right click on the mark is refused while the panel is shut, so the tooltip leads with the refusal while it lasts.
  check("tooltip leads with a refusal while it lasts", tip({ actionStatus: "The AirPods are not in an ear." }), "The AirPods are not in an ear.")
  check("tooltip without a refusal", tip({ actionStatus: "" }), "AirPods Pro 2 · L 65% R 82% · Adaptive")

  // n, then c and b while n is still running: no change waits on another control's change.
  const caOn = { field: "conversationalAwareness", change: Model.switchChange("conversational_awareness", true), value: true }
  const caOff = { field: "conversationalAwareness", change: Model.switchChange("conversational_awareness", false), value: false }
  const budOn = { field: "oneBudANC", change: Model.switchChange("one_bud_anc", true), value: true }
  const waiting = Model.queueChange(Model.queueChange([], caOn), budOn)
  check("changes to two other controls wait in the order they came",
    waiting.map(entry => entry.field), ["conversationalAwareness", "oneBudANC"])
  check("two changes to one control send the last",
    Model.queueChange([caOn], caOff).map(entry => [entry.field, entry.change.value]), [["conversationalAwareness", "false"]])
  check("a newer change to a waiting control replaces it and keeps the other, value and all",
    Model.queueChange(waiting, caOff).map(entry => [entry.field, entry.change.value, entry.value]),
    [["oneBudANC", "true", true], ["conversationalAwareness", "false", false]])

  // Each waiting change stays shown over reads until its own command answers.
  const holds = Model.holdChange(Model.holdChange(Model.holdChange(null, "noiseMode", Model.NOISE_ANC),
    "conversationalAwareness", true), "oneBudANC", true)
  const shownValues = settled => [settled.status.noiseMode, settled.status.conversationalAwareness, settled.status.oneBudANC]
  const stale = Model.settleHolds(Model.parseStatus(
    '{"schema_version":1,"connected":true,"noise_mode":2,"conversational_awareness":false,"one_bud_anc_mode":false}'), holds)
  check("every waiting change stays shown over an older read", shownValues(stale), [Model.NOISE_ANC, true, true])
  const noiseAnswered = Model.settleHolds(Model.parseStatus(
    '{"schema_version":1,"connected":true,"noise_mode":1,"conversational_awareness":false,"one_bud_anc_mode":false}'), stale.holds)
  check("the answered change lets go and the waiting ones hold",
    [shownValues(noiseAnswered), noiseAnswered.holds], [[Model.NOISE_ANC, true, true], { conversationalAwareness: true, oneBudANC: true }])
  const allAnswered = Model.settleHolds(Model.parseStatus(
    '{"schema_version":1,"connected":true,"noise_mode":1,"conversational_awareness":true,"one_bud_anc_mode":true}'), noiseAnswered.holds)
  check("nothing is held once every change is answered", allAnswered.holds, null)
  check("a refused change lets go of its own hold only",
    Model.releaseHold(noiseAnswered.holds, "conversationalAwareness", [budOn]), { oneBudANC: true })
  check("a refused change keeps the hold of a newer change to the same control",
    Model.releaseHold(Model.holdChange(noiseAnswered.holds, "conversationalAwareness", caOff.value), "conversationalAwareness", [caOff]),
    { conversationalAwareness: false, oneBudANC: true })
  check("the last hold let go leaves none", Model.releaseHold({ oneBudANC: true }, "oneBudANC", []), null)

  if (failures > 0) {
    console.log(failures + " failed")
    throw new Error(failures + " checks failed")
  }
  console.log("model.test.js: all checks passed")
})

Deno.test("PodRow.qml paints every Text with a text-contrast ink", () => {
  const source = Deno.readTextFileSync(new URL("../PodRow.qml", import.meta.url))
  const textInks = new Set(["foreground", "quiet", "lowBatteryText"])
  // Sample input: "Text {\n ... color: podRow.low ? podRow.colors.lowBatteryText : podRow.colors.foreground\n ... }".
  const blocks = [...source.matchAll(/\bText\s*\{[^}]*\}/g)]
  if (blocks.length < 3) throw new Error("PodRow.qml Text blocks shrank to " + blocks.length)
  for (const [block] of blocks) {
    const colorLine = block.match(/^\s*color:.*$/m)
    if (!colorLine) throw new Error("PodRow.qml Text block has no color: line")
    const roles = [...colorLine[0].matchAll(/podRow\.colors\.([A-Za-z0-9_]+)/g)].map(match => match[1])
    if (roles.length === 0) throw new Error("PodRow.qml Text color uses no podRow.colors role: " + colorLine[0].trim())
    for (const role of roles) {
      if (!textInks.has(role)) throw new Error("PodRow.qml Text uses non-text ink: " + role)
    }
  }
  if (!source.includes("podRow.low ? podRow.colors.lowBattery : podRow.colors.meterFill")) {
    throw new Error("PodRow.qml meter bar no longer uses graphic ink lowBattery")
  }
  const panel = Deno.readTextFileSync(new URL("../Panel.qml", import.meta.url))
  // Sample input: "    lowBatteryText: urgent," and "  readonly property color urgent: inkColor(inks.error)".
  if (!/^\s*lowBatteryText: urgent,$/m.test(panel)) throw new Error("Panel.qml lowBatteryText is not the text ink urgent")
  if (!/^\s*readonly property color urgent: inkColor\(inks\.error\)$/m.test(panel)) {
    throw new Error("Panel.qml urgent is not inks.error, the 4.5:1 text ink")
  }
})

Deno.test("Model.showsEarDetection hides Ear detection for an unknown model", () => {
  const source = Deno.readTextFileSync(new URL("../Model.js", import.meta.url))
  const Model = new Function(source + "; return { parseStatus, showsEarDetection }")()
  const cases = [
    ["known model connected", '{"schema_version":1,"connected":true,"model_int":10}', true],
    ["unknown model connected", '{"schema_version":1,"connected":true,"model_int":0}', false],
    ["missing model_int connected", '{"schema_version":1,"connected":true}', false],
    ["known model disconnected", '{"schema_version":1,"connected":false,"model_int":10}', false],
  ]
  for (const [label, raw, expected] of cases) {
    const actual = Model.showsEarDetection(Model.parseStatus(raw))
    if (actual !== expected) throw new Error(label + ": expected " + expected + ", got " + actual)
  }
})
