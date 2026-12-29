// Plasma-only display helpers; shared status parsing, labels and command words live in Model.js.

// The Adaptive slider and the wheel move in steps of this many percent.
var ADAPTIVE_STEP = 5
var ADAPTIVE_MAX = 100

// One wheel notch in eighths of a degree; touchpads send smaller deltas that add up to it.
var WHEEL_NOTCH = 120

// Plasma runs executable sources through sh, so every command is built from validated ASCII words only.
var PODS_PREFIX = "PATH=\"$HOME/.local/bin:$PATH\" pods"
var STATUS_COMMAND = PODS_PREFIX + " status"

// Plasmoid.status names, mapped onto PlasmaCore.Types in main.qml.
var STATUS_ACTIVE = "active"
var STATUS_PASSIVE = "passive"
var STATUS_ATTENTION = "attention"
var STATUS_HIDDEN = "hidden"

// Sample input: exit 0 with the status line on stdout, or exit 69 with "pods is not running" on stderr.
function readStatus(core, exitCode, stdout) {
  if (exitCode !== 0) return { daemonUp: false, status: core.defaultStatus() }
  var status = core.parseStatus(stdout)
  status.adaptiveNoiseLevel = snapAdaptive(status.adaptiveNoiseLevel)
  return { daemonUp: true, status: status }
}

function iconName(core, status) {
  return "pods-" + core.markVariant(status.isHeadset, status.isProSeries) + "-symbolic"
}

function displayName(core, status) {
  return status.modelName || status.deviceName || core.DEFAULT_NAME
}

function hasBattery(core, status) {
  var parts = status.isHeadset ? [status.headset] : [status.left, status.right, status.caseBattery]
  for (var i = 0; i < parts.length; i++) {
    if (parts[i].level !== core.LEVEL_UNKNOWN) return true
  }
  return false
}

// Lowest worn percentage for the panel label, with low checked across every worn bud.
function panelBattery(core, status) {
  var level = core.lowestLevel(status.isHeadset, status.left, status.right, status.headset)
  var low = core.anyLow(status.isHeadset, status.left, status.right, status.headset)
  if (level === core.LEVEL_UNKNOWN) return { level: core.LEVEL_UNKNOWN, text: "", low: false }
  return { level: level, text: level + "%", low: low }
}

function caseMeta(core, status) {
  var lid = core.lidText(status.lidState)
  if (lid !== "") return lid
  return core.podMeta({ charging: status.caseBattery.charging, inEar: false })
}

function batteryRow(core, label, pod, meta) {
  return {
    label: label,
    level: pod.level,
    text: core.levelText(pod.level),
    fraction: core.levelFraction(pod.level),
    meta: meta,
    low: core.isLow(pod)
  }
}

// Only heard parts get a row, so a case left at home does not draw an empty bar.
function batteryRows(core, status) {
  if (status.isHeadset) {
    if (status.headset.level === core.LEVEL_UNKNOWN) return []
    return [batteryRow(core, core.LABEL_HEADPHONES, status.headset,
      core.podMeta({ charging: status.headset.charging, inEar: false }))]
  }
  var rows = []
  if (status.left.level !== core.LEVEL_UNKNOWN) {
    rows.push(batteryRow(core, core.LABEL_LEFT, status.left, core.podMeta(status.left)))
  }
  if (status.right.level !== core.LEVEL_UNKNOWN) {
    rows.push(batteryRow(core, core.LABEL_RIGHT, status.right, core.podMeta(status.right)))
  }
  if (status.caseBattery.level !== core.LEVEL_UNKNOWN) {
    rows.push(batteryRow(core, core.LABEL_CASE, status.caseBattery, caseMeta(core, status)))
  }
  return rows
}

function availableModes(core, status) {
  if (!status.connected) return []
  return core.availableModes(status.supportsNoiseControl, status.supportsNoiseOff, status.supportsAdaptive)
}

// An unknown current mode has no next one, so the cycle starts at the head instead.
function nextMode(core, status) {
  var modes = availableModes(core, status)
  if (modes.length === 0) return core.NOISE_UNKNOWN
  var at = modes.indexOf(status.noiseMode)
  return at < 0 ? modes[0] : modes[(at + 1) % modes.length]
}

function snapAdaptive(level) {
  var n = Number(level)
  if (!isFinite(n)) return 0
  return Math.max(0, Math.min(ADAPTIVE_MAX, Math.round(n / ADAPTIVE_STEP) * ADAPTIVE_STEP))
}

function stepAdaptive(level, steps) {
  return snapAdaptive(snapAdaptive(level) + steps * ADAPTIVE_STEP)
}

// Follows Plasma's slider direction rule so both surfaces move the same way with natural scrolling.
function wheelSteps(carried, deltaX, deltaY, inverted) {
  var delta = (deltaY || -deltaX) * (inverted ? -1 : 1)
  var total = carried + delta
  var steps = Math.trunc(total / WHEEL_NOTCH)
  return { steps: steps, remainder: total - steps * WHEEL_NOTCH }
}

function subtitle(core, daemonUp, status) {
  if (!daemonUp) return core.DAEMON_DOWN_TEXT
  if (!status.ok) return status.lastError
  if (!status.connected) return core.NOT_CONNECTED_TEXT
  if (availableModes(core, status).indexOf(status.noiseMode) >= 0) return core.noiseModeName(status.noiseMode)
  return core.CONNECTED_TEXT
}

// A middle click or the wheel changes the mode with the popup shut, so a refusal leads while its message lasts.
function toolTipSubText(errorText, subtitle, batteryText) {
  if (errorText !== "") return errorText
  return batteryText === "" ? subtitle : subtitle + ", " + batteryText
}

// Passive lets the system tray fold the widget away while there is nothing to show.
function plasmoidStatus(core, daemonUp, status, hideWhenDisconnected) {
  if (!daemonUp || !status.ok) return STATUS_ACTIVE
  if (hideWhenDisconnected && !status.connected) return STATUS_HIDDEN
  if (!status.connected && !hasBattery(core, status)) return STATUS_PASSIVE
  if (panelBattery(core, status).low) return STATUS_ATTENTION
  return STATUS_ACTIVE
}

// Wraps one validated Model.js change into the shell string Plasma's executable engine takes.
function shellCommand(change) {
  if (!change || typeof change.key !== "string" || typeof change.value !== "string") return ""
  if (!/^[a-z_]+$/.test(change.key) || !/^[a-z0-9]+$/.test(change.value)) return ""
  return PODS_PREFIX + " set " + change.key + " " + change.value
}

function modeCommand(core, mode) {
  return shellCommand(core.noiseChange(mode))
}

function earCommand(core, behavior) {
  return shellCommand(core.earChange(behavior))
}

function adaptiveCommand(core, level) {
  return shellCommand(core.adaptiveChange(snapAdaptive(level)))
}

function switchCommand(core, key, on) {
  return shellCommand(core.switchChange(key, on === true))
}

// A copy with one field replaced, so a click shows at once and the next poll can overwrite it.
function withField(status, field, value) {
  var copy = {}
  for (var key in status) copy[key] = status[key]
  copy[field] = value
  return copy
}

function commandFailureText(core, exitCode, stderr) {
  return core.commandFailureText(exitCode, true, stderr)
}

// Kirigami.InlineMessage draws its text as AutoText, so it gets escaped markup that always renders literally.
function inlineMessageText(text) {
  var value = String(text || "")
  if (value === "") return ""
  var escaped = value.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;")
  return "<p>" + escaped + "</p>"
}
