pragma ComponentBehavior: Bound

import QtQuick
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.plasma5support as Plasma5Support
import org.kde.kirigami as Kirigami
import "Model.js" as Model
import "PodsModel.js" as PodsModel

PlasmoidItem {
    id: root

    property bool daemonUp: false
    property var status: Model.defaultStatus()
    // The changes the popup already shows, one per control, held over polls until the daemon reports them.
    property var pending: null
    property string errorText: ""
    // The one change whose command runs now, as send() built it; null when none runs.
    property var running: null
    // A change to another control waits its turn; a newer change to a waiting control replaces it, as a wheel needs.
    property var queued: []

    readonly property var battery: PodsModel.panelBattery(Model, status)
    readonly property string subtitle: PodsModel.subtitle(Model, daemonUp, status)
    // The same bounds and default as contents/config/main.xml.
    readonly property int minPollSeconds: 1
    readonly property int maxPollSeconds: 60
    readonly property int defaultPollSeconds: 5
    // Re-clamped on read so a hand-edited config cannot poison the timer.
    readonly property int pollMs: Math.max(minPollSeconds,
        Math.min(maxPollSeconds, Plasmoid.configuration.pollSeconds || defaultPollSeconds)) * 1000
    readonly property int settleHoldMs: 4000
    readonly property int settlePollMs: 400
    readonly property int errorLifetimeMs: 5000

    Plasmoid.icon: PodsModel.iconName(Model, status)
    readonly property int panelStatus: {
        const name = PodsModel.plasmoidStatus(Model, daemonUp, status,
            Plasmoid.configuration.hideWhenDisconnected)
        if (name === PodsModel.STATUS_HIDDEN) return PlasmaCore.Types.HiddenStatus
        if (name === PodsModel.STATUS_PASSIVE) return PlasmaCore.Types.PassiveStatus
        if (name === PodsModel.STATUS_ATTENTION) return PlasmaCore.Types.NeedsAttentionStatus
        return PlasmaCore.Types.ActiveStatus
    }

    toolTipTextFormat: Text.PlainText
    toolTipMainText: daemonUp ? PodsModel.displayName(Model, status) : Model.DEFAULT_NAME
    toolTipSubText: PodsModel.toolTipSubText(errorText, subtitle, battery.text)

    switchWidth: Kirigami.Units.gridUnit * 12
    switchHeight: Kirigami.Units.gridUnit * 12

    compactRepresentation: CompactRepresentation { applet: root }
    fullRepresentation: FullRepresentation { applet: root }

    Component.onCompleted: syncStatus()
    onPanelStatusChanged: Qt.callLater(syncStatus)
    onExpandedChanged: {
        if (expanded) refresh()
        else Qt.callLater(syncStatus)
    }

    // Plasma restores its own saved status as the popup closes, so this one is written after it.
    function syncStatus() {
        if (!root.expanded) Plasmoid.status = root.panelStatus
    }

    function refresh() {
        runner.connectSource(PodsModel.STATUS_COMMAND)
    }

    function send(command, field, value) {
        if (command === "") return
        const entry = { field: field, command: command, value: value }
        if (running !== null) {
            pending = Model.holdChange(pending, field, value)
            status = PodsModel.withField(status, field, value)
            queued = Model.queueChange(queued, entry)
            settleTimer.restart()
            return
        }
        start(entry)
    }

    // A read or the settle timer can let go of a waiting change's hold, so each command holds again as it goes out.
    function start(entry) {
        pending = Model.holdChange(pending, entry.field, entry.value)
        status = PodsModel.withField(status, entry.field, entry.value)
        running = entry
        settleTimer.restart()
        runner.connectSource(entry.command)
    }

    function setMode(mode) {
        if (mode === status.noiseMode || PodsModel.availableModes(Model, status).indexOf(mode) < 0) return
        send(PodsModel.modeCommand(Model, mode), "noiseMode", mode)
    }

    function cycleMode() {
        const next = PodsModel.nextMode(Model, status)
        if (next !== Model.NOISE_UNKNOWN) setMode(next)
    }

    function setAdaptive(level) {
        if (!status.connected || status.noiseMode !== Model.NOISE_ADAPTIVE) return
        const snapped = PodsModel.snapAdaptive(level)
        if (snapped === status.adaptiveNoiseLevel) return
        send(PodsModel.adaptiveCommand(Model, snapped), "adaptiveNoiseLevel", snapped)
    }

    function stepAdaptive(steps) {
        if (!status.connected || status.noiseMode !== Model.NOISE_ADAPTIVE) return
        setAdaptive(PodsModel.stepAdaptive(status.adaptiveNoiseLevel, steps))
    }

    function setConversationAwareness(on) {
        send(PodsModel.switchCommand(Model, "conversational_awareness", on), "conversationalAwareness", on)
    }

    function setOneBudAnc(on) {
        send(PodsModel.switchCommand(Model, "one_bud_anc", on), "oneBudANC", on)
    }

    function setEarDetection(behavior) {
        send(PodsModel.earCommand(Model, behavior), "earDetectionBehavior", behavior)
    }

    function applyStatus(exitCode, stdout) {
        const read = PodsModel.readStatus(Model, exitCode, stdout)
        const settled = Model.settleHolds(read.status, pending)
        daemonUp = read.daemonUp
        pending = settled.holds
        if (pending === null) settleTimer.stop()
        status = settled.status
    }

    function commandFinished(exitCode, stderr) {
        const finished = running
        running = null
        if (exitCode !== 0) {
            // Only the refused control lets go; the poll here shows the daemon's value for it.
            pending = Model.releaseHold(pending, finished.field, queued)
            if (pending === null) settleTimer.stop()
            errorText = PodsModel.commandFailureText(Model, exitCode, stderr)
            errorTimer.restart()
            refresh()
        } else {
            settlePoll.restart()
        }
        if (queued.length > 0) {
            const next = queued[0]
            queued = queued.slice(1)
            start(next)
        }
    }

    Plasma5Support.DataSource {
        id: runner
        engine: "executable"
        connectedSources: []
        onNewData: (source, data) => {
            disconnectSource(source)
            if (source === PodsModel.STATUS_COMMAND) root.applyStatus(data["exit code"], data["stdout"])
            else if (root.running !== null && source === root.running.command)
                root.commandFinished(data["exit code"], data["stderr"])
        }
    }

    Timer {
        interval: root.pollMs
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: root.refresh()
    }

    Timer {
        // A change that altered nothing leaves the daemon silent, so the hold has to end on its own.
        id: settleTimer
        interval: root.settleHoldMs
        onTriggered: {
            root.pending = null
            root.refresh()
        }
    }

    Timer {
        id: settlePoll
        interval: root.settlePollMs
        onTriggered: root.refresh()
    }

    Timer {
        id: errorTimer
        interval: root.errorLifetimeMs
        onTriggered: root.errorText = ""
    }
}
