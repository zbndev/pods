// PodsModel.js and Model.js have no exports, so the harness evaluates both directly as QML does.

function loadQmlJs(relativePath) {
  const source = Deno.readTextFileSync(new URL(relativePath, import.meta.url))
  const names = [...source.matchAll(/^(?:function|var) ([A-Za-z_][A-Za-z0-9_]*)/gm)].map((match) => match[1])
  return new Function(source + "; return { " + names.join(", ") + " }")()
}

const Core = loadQmlJs("../Model.js")
const Plasma = loadQmlJs("../packaging/plasma-widget/com.superwhisper.pods/contents/ui/PodsModel.js")

function assertEq(actual, expected, label) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`${label}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`)
  }
}

function statusLine(overrides = {}) {
  return JSON.stringify({
    schema_version: 1,
    connected: true,
    device_name: "Test AirPods Pro",
    model_name: "AirPods Pro 2",
    model_int: 12,
    is_pro_series: true,
    supports_noise_control: true,
    supports_noise_off: true,
    supports_adaptive: true,
    supports_conversational_awareness: true,
    supports_one_bud_anc: true,
    noise_mode: 1,
    adaptive_noise_level: 50,
    conversational_awareness: false,
    ear_detection_behavior: 0,
    one_bud_anc_mode: false,
    lid_state: 2,
    left: { available: true, level: 60, charging: false, in_ear: true },
    right: { available: true, level: 18, charging: false, in_ear: false },
    case: { available: true, level: 90, charging: true },
    headset: { available: false, level: 0, charging: false },
    ...overrides,
  })
}

const maxLine = statusLine({
  model_name: "AirPods Max",
  model_int: 10,
  is_pro_series: false,
  is_headset: true,
  supports_adaptive: false,
  supports_conversational_awareness: false,
  supports_one_bud_anc: false,
  left: { available: false },
  right: { available: false },
  case: { available: false },
  headset: { available: true, level: 55, charging: false },
})

Deno.test("readStatus delegates to Model.js and treats any failed run as a stopped daemon", () => {
  assertEq(Plasma.readStatus(Core, 69, "").daemonUp, false, "exit 69")
  assertEq(Plasma.readStatus(Core, 127, "").daemonUp, false, "pods missing")
  const read = Plasma.readStatus(Core, 0, statusLine({ adaptive_noise_level: 37 }))
  assertEq([read.daemonUp, read.status.ok, read.status.adaptiveNoiseLevel], [true, true, 35], "exit 0 snaps level")
  const bad = Plasma.readStatus(Core, 0, "{not json")
  assertEq([bad.daemonUp, bad.status.ok], [true, false], "bad json keeps daemonUp")
})

Deno.test("panel battery is the lowest pod and warns when any worn bud is low", () => {
  const status = Core.parseStatus(statusLine())
  assertEq(Plasma.panelBattery(Core, status), { level: 18, text: "18%", low: true }, "lowest")
  const charging = Core.parseStatus(statusLine({ right: { available: true, level: 18, charging: true } }))
  assertEq(Plasma.panelBattery(Core, charging).low, false, "charging is never low")
  const mixedLow = Core.parseStatus(statusLine({
    left: { available: true, level: 10, charging: true, in_ear: false },
    right: { available: true, level: 15, charging: false, in_ear: true },
  }))
  assertEq(Plasma.panelBattery(Core, mixedLow), { level: 10, text: "10%", low: true }, "charging left does not hide low right")
  const edge = Core.parseStatus(statusLine({ right: { available: true, level: 20 } }))
  assertEq(Plasma.panelBattery(Core, edge).low, true, "20 is low")
  const above = Core.parseStatus(statusLine({ right: { available: true, level: 21 } }))
  assertEq(Plasma.panelBattery(Core, above).low, false, "21 is not")
  const caseOnly = Core.parseStatus(statusLine({ left: { available: false }, right: { available: false } }))
  assertEq(Plasma.panelBattery(Core, caseOnly), { level: -1, text: "", low: false }, "case is not summarised")
  assertEq(Plasma.panelBattery(Core, Core.parseStatus(maxLine)).text, "55%", "headset")
})

Deno.test("battery rows carry labels, meta and the case lid", () => {
  const rows = Plasma.batteryRows(Core, Core.parseStatus(statusLine({ lid_state: 1 })))
  assertEq(rows.map((row) => [row.label, row.text, row.meta, row.low]), [
    ["Left", "60%", "In ear", false],
    ["Right", "18%", "", true],
    ["Case", "90%", "Closed", false],
  ], "rows")
  assertEq(rows[0].fraction, 0.6, "fraction")
  const unknownLid = Plasma.batteryRows(Core, Core.parseStatus(statusLine()))
  assertEq(unknownLid[2].meta, "Charging", "case charging without a lid state")
  const max = Plasma.batteryRows(Core, Core.parseStatus(maxLine))
  assertEq(max.map((row) => [row.label, row.text, row.meta]), [["Headphones", "55%", ""]], "headset")
  assertEq(Plasma.batteryRows(Core, Core.defaultStatus()), [], "nothing heard")
})

Deno.test("case and headset charging labels come from Model.js", () => {
  const stub = { ...Core, lidText: () => "", podMeta: () => "X" }
  assertEq(Plasma.caseMeta(stub, { lidState: Core.LID_OPEN, caseBattery: { charging: true } }), "X", "case charging")
  const headset = Core.parseStatus(maxLine)
  headset.headset.charging = true
  assertEq(Plasma.batteryRows(stub, headset)[0].meta, "X", "headset charging")
})

Deno.test("icons, names and subtitles", () => {
  const pro = Core.parseStatus(statusLine())
  assertEq(Plasma.iconName(Core, pro), "pods-pro-symbolic", "pro icon")
  assertEq(Plasma.iconName(Core, Core.parseStatus(maxLine)), "pods-max-symbolic", "max icon")
  assertEq(Plasma.iconName(Core, Core.parseStatus(statusLine({ is_pro_series: false }))), "pods-buds-symbolic", "buds icon")
  assertEq(Plasma.displayName(Core, Core.parseStatus(statusLine({ model_name: "" }))), "Test AirPods Pro", "device name")
  assertEq(Plasma.displayName(Core, Core.defaultStatus()), "AirPods", "fallback name")
  assertEq(Plasma.subtitle(Core, false, pro), "Pods is not running", "down")
  assertEq(Plasma.subtitle(Core, true, pro), "Noise Cancellation", "mode")
  assertEq(Plasma.subtitle(Core, true, Core.parseStatus(statusLine({ connected: false }))), "Not connected", "away")
  assertEq(Plasma.subtitle(Core, true, Core.parseStatus(statusLine({ supports_noise_control: false }))), "Connected", "no modes")
  assertEq(Plasma.subtitle(Core, true, Core.parseStatus("{")), "Could not read the pods status file", "bad line")
})

Deno.test("listening modes keep the popup order and cycle within it", () => {
  const status = Core.parseStatus(statusLine())
  assertEq(Plasma.availableModes(Core, status).map(Core.noiseModeName), [
    "Off",
    "Transparency",
    "Adaptive",
    "Noise Cancellation",
  ], "order")
  const pro3 = Core.parseStatus(statusLine({ supports_noise_off: false }))
  assertEq(Plasma.availableModes(Core, pro3), [Core.NOISE_TRANSPARENCY, Core.NOISE_ADAPTIVE, Core.NOISE_ANC], "no off")
  assertEq(Plasma.availableModes(Core, Core.parseStatus(statusLine({ connected: false }))), [], "away")
  assertEq(Plasma.nextMode(Core, status), Core.NOISE_OFF, "anc wraps to off")
  assertEq(Plasma.nextMode(Core, Core.parseStatus(statusLine({ noise_mode: 2 }))), Core.NOISE_ADAPTIVE, "transparency")
  assertEq(Plasma.nextMode(Core, Core.parseStatus(statusLine({ noise_mode: -1 }))), Core.NOISE_OFF, "unknown starts at head")
  assertEq(Plasma.nextMode(Core, Core.parseStatus(statusLine({ supports_noise_control: false }))), -1, "none")
})

Deno.test("adaptive level snaps to 5 percent and clamps", () => {
  assertEq([0, 2, 3, 47, 48, 99, 140, -8].map(Plasma.snapAdaptive), [0, 0, 5, 45, 50, 100, 100, 0], "snap")
  assertEq(Plasma.snapAdaptive("abc"), 0, "garbage")
  assertEq(Plasma.stepAdaptive(50, 1), 55, "up")
  assertEq(Plasma.stepAdaptive(50, -3), 35, "down three")
  assertEq(Plasma.stepAdaptive(98, 1), 100, "top")
  assertEq(Plasma.stepAdaptive(2, -1), 0, "bottom")
})

Deno.test("wheel steps follow physical direction and carry part notches", () => {
  assertEq(Plasma.wheelSteps(0, 0, 120, false), { steps: 1, remainder: 0 }, "one notch up")
  assertEq(Plasma.wheelSteps(0, 0, -120, false), { steps: -1, remainder: 0 }, "one notch down")
  assertEq(Plasma.wheelSteps(0, 0, 120, true), { steps: -1, remainder: 0 }, "inverted up goes down")
  assertEq(Plasma.wheelSteps(0, 0, -120, true), { steps: 1, remainder: 0 }, "inverted down goes up")
  assertEq(Plasma.wheelSteps(0, -120, 0, false), { steps: 1, remainder: 0 }, "horizontal right raises")
  assertEq(Plasma.wheelSteps(0, 120, 0, false), { steps: -1, remainder: 0 }, "horizontal left lowers")
  assertEq(Plasma.wheelSteps(0, -120, 0, true), { steps: -1, remainder: 0 }, "inverted horizontal flips")
  assertEq(Plasma.wheelSteps(0, 120, 120, false), { steps: 1, remainder: 0 }, "vertical wins over horizontal")
  let carried = 0
  for (let i = 1; i <= 7; i++) {
    const part = Plasma.wheelSteps(carried, 0, 15, false)
    assertEq(part, { steps: 0, remainder: i * 15 }, `part ${i}`)
    carried = part.remainder
  }
  assertEq(Plasma.wheelSteps(carried, 0, 15, false), { steps: 1, remainder: 0 }, "eighth delta steps once")
  const reversed = Plasma.wheelSteps(60, 0, -120, false)
  assertEq(reversed, { steps: 0, remainder: -60 }, "direction change keeps signed remainder")
  assertEq(Plasma.wheelSteps(reversed.remainder, 0, -60, false), { steps: -1, remainder: 0 }, "carried sign completes down step")
  assertEq(Plasma.wheelSteps(0, 0, 0, false), { steps: 0, remainder: 0 }, "zero delta")
  assertEq(Plasma.wheelSteps(45, 0, 0, true), { steps: 0, remainder: 45 }, "zero delta preserves carried remainder")
})

Deno.test("ear detection visibility follows connection and model", () => {
  assertEq(Plasma.showsEarDetection, undefined, "predicate lives in Model.js only")
  assertEq(Core.showsEarDetection(Core.parseStatus(statusLine())), true, "connected")
  assertEq(Core.showsEarDetection(Core.parseStatus(statusLine({ model_int: 0 }))), false, "unidentified")
  assertEq(Core.showsEarDetection(Core.parseStatus(statusLine({ connected: false }))), false, "disconnected")
})

Deno.test("plasmoid status hides, warns and stays visible when down", () => {
  const status = Core.parseStatus(statusLine())
  assertEq(Plasma.plasmoidStatus(Core, false, Core.defaultStatus()), "active", "down stays visible")
  assertEq(Plasma.plasmoidStatus(Core, true, Core.parseStatus("{")), "active", "bad line stays visible")
  const nothing = Core.parseStatus('{"schema_version":1,"connected":false}')
  assertEq(Plasma.plasmoidStatus(Core, true, nothing), "passive", "nothing nearby")
  const away = Core.parseStatus(statusLine({ connected: false, right: { available: true, level: 80 } }))
  assertEq(Plasma.plasmoidStatus(Core, true, away), "active", "advertising")
  assertEq(Plasma.plasmoidStatus(Core, true, status), "attention", "low")
  const mixedLow = Core.parseStatus(statusLine({
    left: { available: true, level: 10, charging: true },
    right: { available: true, level: 15, charging: false },
  }))
  assertEq(Plasma.plasmoidStatus(Core, true, mixedLow), "attention", "low bud warns even when other bud is lower and charging")
  const fine = Core.parseStatus(statusLine({ right: { available: true, level: 80 } }))
  assertEq(Plasma.plasmoidStatus(Core, true, fine), "active", "fine")
})

Deno.test("hide when disconnected hides only a readable, disconnected status", () => {
  const nothing = Core.parseStatus('{"schema_version":1,"connected":false}')
  assertEq(Plasma.plasmoidStatus(Core, true, nothing, true), "hidden", "nothing nearby")
  const away = Core.parseStatus(statusLine({ connected: false }))
  assertEq(Plasma.plasmoidStatus(Core, true, away, true), "hidden", "advertising")
  assertEq(Plasma.plasmoidStatus(Core, true, away, false), "attention", "setting off")
  assertEq(Plasma.plasmoidStatus(Core, false, Core.defaultStatus(), true), "active", "down stays visible")
  assertEq(Plasma.plasmoidStatus(Core, true, Core.parseStatus("{"), true), "active", "bad line stays visible")
  const fine = Core.parseStatus(statusLine({ right: { available: true, level: 80 } }))
  assertEq(Plasma.plasmoidStatus(Core, true, fine, true), "active", "connected")
})

Deno.test("commands are built only from validated Model.js words", () => {
  const prefix = 'PATH="$HOME/.local/bin:$PATH" pods'
  assertEq(Plasma.STATUS_COMMAND, prefix + " status", "status")
  assertEq(Plasma.modeCommand(Core, Core.NOISE_ADAPTIVE), prefix + " set noise adaptive", "mode")
  assertEq(Plasma.modeCommand(Core, Core.NOISE_ANC), prefix + " set noise anc", "anc")
  assertEq(Plasma.modeCommand(Core, 9), "", "mode out of range")
  assertEq(Plasma.earCommand(Core, 1), prefix + " set ear_detection both", "ear")
  assertEq(Plasma.earCommand(Core, -1), "", "ear out of range")
  assertEq(Plasma.adaptiveCommand(Core, 47), prefix + " set adaptive_level 45", "adaptive snaps")
  assertEq(Plasma.switchCommand(Core, "one_bud_anc", true), prefix + " set one_bud_anc true", "switch on")
  assertEq(Plasma.switchCommand(Core, "conversational_awareness", false), prefix + " set conversational_awareness false", "off")
  assertEq(Plasma.switchCommand(Core, "microphone", true), "", "unknown switch rejected")
  for (
    const bad of [
      null,
      { key: "noise", value: "anc; rm -rf ~" },
      { key: "noise", value: "$(id)" },
      { key: "ear_detection", value: "one\nboth" },
      { key: "noise; id", value: "anc" },
    ]
  ) {
    assertEq(Plasma.shellCommand(bad), "", JSON.stringify(bad))
  }
})

Deno.test("optimistic values hold until the daemon agrees", () => {
  const status = Core.parseStatus(statusLine())
  const shown = Plasma.withField(status, "noiseMode", Core.NOISE_TRANSPARENCY)
  assertEq([shown.noiseMode, status.noiseMode], [2, 1], "copy leaves the source alone")
  const pending = Core.holdChange(null, "noiseMode", Core.NOISE_TRANSPARENCY)
  const held = Core.settleHolds(status, pending)
  assertEq([held.status.noiseMode, held.holds], [2, pending], "old poll is held over")
  const agreed = Core.settleHolds(Core.parseStatus(statusLine({ noise_mode: 2 })), pending)
  assertEq([agreed.status.noiseMode, agreed.holds], [2, null], "agreement clears")
  assertEq(Core.settleHolds(status, null).holds, null, "nothing pending")
  const unread = Core.settleHolds(Core.parseStatus("{"), pending)
  assertEq([unread.status.noiseMode, unread.holds], [-1, pending], "bad line is not overridden and keeps the hold")
  assertEq(Core.settleHolds(status, { bogus: 1 }).status.bogus, undefined, "unknown field ignored")
})

// Sample input: main.qml's own "    function name(args) {" blocks, each closed by a "    }" line at the same indent.
function loadWidget(scope) {
  const lines = Deno.readTextFileSync(
    new URL("../packaging/plasma-widget/com.superwhisper.pods/contents/ui/main.qml", import.meta.url)).split("\n")
  const kept = []
  const names = []
  let inFunction = false
  for (const line of lines) {
    if (line.startsWith("    function ")) {
      inFunction = true
      names.push(line.slice("    function ".length, line.indexOf("(")))
    }
    if (inFunction) kept.push(line)
    if (inFunction && line === "    }") inFunction = false
  }
  // QML resolves the widget's properties by name, which a with block over the stub root reproduces.
  return new Function("root", "with (root) {\n" + kept.join("\n") + "\nreturn { " + names.join(", ") + " }\n}")(scope)
}

function stubTimer() {
  return { restarts: 0, restart() { this.restarts++ }, stop() {} }
}

Deno.test("a change to one control is never lost to a change to another", () => {
  const started = []
  const root = {
    Model: Core, PodsModel: Plasma, daemonUp: true, status: Core.parseStatus(statusLine()), pending: null,
    errorText: "", running: null, queued: [],
    settleTimer: stubTimer(), settlePoll: stubTimer(), errorTimer: stubTimer(),
    runner: { connectSource(command) { started.push(command) } },
  }
  const widget = loadWidget(root)
  const prefix = 'PATH="$HOME/.local/bin:$PATH" pods '
  // A middle click, then three presses in the popup while the first command still runs.
  widget.setMode(Core.NOISE_TRANSPARENCY)
  widget.setConversationAwareness(true)
  widget.setOneBudAnc(true)
  widget.setConversationAwareness(false)
  assertEq(started, [prefix + "set noise transparency"], "one command runs at a time")
  assertEq([root.status.noiseMode, root.status.conversationalAwareness, root.status.oneBudANC], [2, false, true],
    "every change shows at once")
  widget.commandFinished(1, "The AirPods are not in an ear.")
  assertEq(started, [prefix + "set noise transparency", prefix + "status", prefix + "set one_bud_anc true"],
    "a refusal re-reads and still sends the next waiting change")
  assertEq([root.errorText, root.pending, root.settlePoll.restarts],
    ["The AirPods are not in an ear.", { conversationalAwareness: false, oneBudANC: true }, 0],
    "only the refused control lets go of its hold")
  widget.applyStatus(0, statusLine({ conversational_awareness: true }))
  assertEq([root.status.noiseMode, root.status.conversationalAwareness, root.status.oneBudANC], [1, false, true],
    "the re-read shows the refused mode and keeps the waiting changes")
  // A read that agrees with a waiting change lets go of its hold before the change goes out.
  widget.applyStatus(0, statusLine())
  assertEq(root.pending, { oneBudANC: true }, "the waiting change's hold was let go")
  widget.commandFinished(0, "")
  assertEq(started.at(-1), prefix + "set conversational_awareness false", "the last change to a control goes out last")
  assertEq([root.status.conversationalAwareness, root.pending.conversationalAwareness], [false, false],
    "a change that waited is held again as it goes out")
  assertEq([root.queued, root.settlePoll.restarts], [[], 1], "the queue drains")
  // Ear detection goes out first, so the newer switch change still waits after the refusal.
  widget.setEarDetection(Core.EAR_DISABLED)
  widget.setConversationAwareness(true)
  widget.commandFinished(1, "The AirPods are not in an ear.")
  assertEq([root.pending.conversationalAwareness, root.queued.map(entry => entry.field), started.at(-1)],
    [true, ["conversationalAwareness"], prefix + "set ear_detection off"],
    "a refusal keeps the hold of a newer change to the same control")
  assertEq(root.pending.oneBudANC, true, "the refusal keeps the other control's hold")
})

Deno.test("an Adaptive level goes out only in Adaptive mode", () => {
  const started = []
  const root = {
    Model: Core, PodsModel: Plasma, daemonUp: true, status: Core.parseStatus(statusLine()), pending: null,
    errorText: "", running: null, queued: [],
    settleTimer: stubTimer(), settlePoll: stubTimer(), errorTimer: stubTimer(),
    runner: { connectSource(command) { started.push(command) } },
  }
  const widget = loadWidget(root)
  const prefix = 'PATH="$HOME/.local/bin:$PATH" pods '
  widget.setAdaptive(75)
  assertEq(started, [], "other mode sends nothing")
  root.status = Core.parseStatus(statusLine({ noise_mode: 3 }))
  widget.setAdaptive(75)
  assertEq(started, [prefix + "set adaptive_level 75"], "Adaptive mode sends the snapped level")
  started.length = 0
  root.running = null
  root.pending = null
  root.queued = []
  root.status = Core.parseStatus(statusLine({ noise_mode: 3, connected: false }))
  widget.setAdaptive(75)
  assertEq(started, [], "disconnected sends nothing")
})

Deno.test("errors delegate to Model.js and inline messages escape markup", () => {
  assertEq(Plasma.commandFailureText(Core, 69, "anything"), "Pods is not running", "down")
  assertEq(
    Plasma.commandFailureText(Core, 2, "That setting does not take this value.\nValues: off, anc\n"),
    "That setting does not take this value.",
    "first line",
  )
  assertEq(Plasma.inlineMessageText(""), "", "empty")
  assertEq(Plasma.inlineMessageText('<b>x</b> & "y"'), "<p>&lt;b&gt;x&lt;/b&gt; &amp; &quot;y&quot;</p>", "escaped")
})

Deno.test("the tooltip leads with a refused change while its message lasts", () => {
  // The middle click and the wheel change the mode with the popup shut, so the refusal shows where the pointer is.
  assertEq(Plasma.toolTipSubText("The AirPods are not in an ear.", "Adaptive", "18%"), "The AirPods are not in an ear.", "refusal")
  assertEq(Plasma.toolTipSubText("", "Adaptive", "18%"), "Adaptive, 18%", "no refusal")
  assertEq(Plasma.toolTipSubText("", "Not connected", ""), "Not connected", "no battery")
})
