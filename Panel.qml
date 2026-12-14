pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Contrast.js" as Contrast
import "Model.js" as Model

Panel {
  id: root
  moduleName: "superwhisper.pods"
  ipcTarget: "pods"
  manageIpc: false

  property int cursorIndex: 0
  property bool cursorActive: false
  property bool cursorFromKeyboard: false

  readonly property var hideSetting: setting("hideWhenDisconnected", true)
  readonly property bool hideWhenDisconnected: typeof hideSetting === "boolean" ? hideSetting : true
  readonly property var percentSetting: setting("showBatteryPercent", false)
  readonly property bool showBatteryPercent: typeof percentSetting === "boolean" ? percentSetting : false
  readonly property color popupText: Commons.Color.popups.text
  readonly property color popupBackground: Commons.Color.popups.background
  readonly property color sourceAccent: inkColor(Contrast.huedInk(Commons.Color.accent, popupText))
  readonly property color sourceUrgent: inkColor(Contrast.huedInk(Commons.Color.urgent, popupText))
  readonly property color focusFill: Style.hoverFillFor(popupText, sourceAccent, sourceUrgent)
  readonly property color trackFill: Style.selectedFillFor(popupText, sourceAccent, sourceUrgent)
  readonly property color toggleOffFill: Style.normalFillFor(popupText, sourceAccent, sourceUrgent)
  readonly property var inks: Contrast.panelInks({
    background: popupBackground,
    foreground: popupText,
    accent: sourceAccent,
    urgent: sourceUrgent,
    focusFill: focusFill,
    focus: Style.hoverBorderFor(popupText, sourceAccent, sourceUrgent),
    track: trackFill,
    toggleOff: Style.normalBorderFor(popupText, sourceAccent, sourceUrgent),
    toggleOn: Style.selectedBorderFor(popupText, sourceAccent, sourceUrgent),
    offFill: toggleOffFill,
    onFill: trackFill
  }, dimOpacity)
  readonly property color foreground: inkColor(inks.text)
  readonly property color quiet: inkColor(inks.quiet)
  readonly property color urgent: inkColor(inks.error)
  readonly property color separator: inkColor(inks.separator)
  readonly property var rowColors: ({
    foreground: foreground,
    quiet: quiet,
    focusFill: focusFill,
    focusInk: inkColor(inks.focus),
    trackFill: trackFill,
    toggleOffFill: toggleOffFill,
    meterTrack: inkColor(inks.meterTrack),
    meterFill: inkColor(inks.meterFill),
    lowBattery: inkColor(inks.lowBattery),
    lowBatteryText: urgent,
    glyph: inkColor(inks.glyph),
    toggleOn: inkColor(inks.toggleOn),
    toggleOff: inkColor(inks.toggleOff),
    toggleOnKnob: inkColor(inks.toggleOnKnob),
    toggleOffKnob: inkColor(inks.toggleOffKnob),
    sliderTrack: inkColor(inks.sliderTrack),
    sliderFill: inkColor(inks.sliderFill)
  })

  readonly property bool clearBar: bar ? bar.transparent : false
  readonly property var barInks: Contrast.barInks(
    clearBar ? barForeground : Commons.Color.bar.text,
    Commons.Color.bar.background, Commons.Color.bar.text, Commons.Color.background,
    clearBar ? "none" : bar?.shell?.barConfig?.background,
    !Style.reduceMotion, dimOpacity,
    Contrast.huedInk(Commons.Color.urgent, clearBar ? barForeground : Commons.Color.bar.text))
  // Low battery outranks the away dim, so a bud running out still reads from across the room.
  readonly property var markInk: pods.lowBattery ? barInks.urgent : pods.hasAirPods ? barInks.mark : barInks.quiet
  readonly property string barPercent: showBatteryPercent && pods.lowestLevel !== Model.LEVEL_UNKNOWN
    ? Model.levelText(pods.lowestLevel) : ""
  readonly property string barTooltip: Model.barTooltip({
    daemonReachable: pods.daemonReachable,
    connected: pods.connected,
    hasBattery: pods.hasBattery,
    name: pods.modelName || pods.deviceName,
    isHeadset: pods.isHeadset,
    left: pods.leftPod,
    right: pods.rightPod,
    headset: pods.headsetBattery,
    hasNoiseControl: modes.length > 0,
    noiseMode: pods.noiseMode,
    actionStatus: pods.actionStatus
  })
  readonly property string fontFamily: Style.font.family
  readonly property real dimOpacity: 0.6
  readonly property PanelContent panelContent: panel.loadedContent as PanelContent
  // Say nothing extra once a section already explains the state.
  readonly property bool guidanceVisible: !pods.hasAirPods && !pods.hasBattery && !pods.schemaUnsupported

  property int phraseIndex: 0

  readonly property int adaptiveStepPercent: 5
  readonly property int phraseIntervalMs: 2800
  // PanelHero's caption tracking.
  readonly property real phraseTracking: 1.2

  // Ten, matching the stock panels.
  readonly property var activePhrases: [
    "All gone Pete Tong",
    "Essential Selection",
    "Genius Bar stumped",
    "Warming the decks",
    "Hands in the air",
    "Ibiza incoming",
    "Rinsing the low end",
    "Big tune loading",
    "Cued and counting in",
    "Ecosystem escaped"
  ]
  readonly property string heroPhraseText: activePhrases[phraseIndex % activePhrases.length]

  readonly property bool adaptiveVisible: pods.hasAirPods && pods.supportsAdaptive && pods.noiseMode === Model.NOISE_ADAPTIVE
  // Three separate capabilities, because a Max 2 has Conversation Awareness and no second bud.
  readonly property bool modesVisible: pods.hasAirPods && modes.length > 0
  readonly property bool caVisible: pods.hasAirPods && pods.supportsConversationalAwareness
  readonly property bool oneBudVisible: pods.hasAirPods && pods.supportsOneBudANC
  readonly property bool earVisible: Model.showsEarDetection({ connected: pods.hasAirPods, modelInt: pods.modelInt })
  readonly property string lidLabel: Model.lidText(pods.lidState)

  // The daemon names the family, so the mark is the shape of the device actually connected.
  readonly property string podsVariant: Model.markVariant(pods.isHeadset, pods.isProSeries)

  // The daemon decides which modes this device has, so no row is drawn that the hardware ignores.
  readonly property var modes: pods.availableModes()
  // The modes up to Adaptive draw above its slider and the rest below, as GNOME draws them.
  readonly property int adaptiveAt: modes.indexOf(Model.NOISE_ADAPTIVE)
  readonly property var headModes: adaptiveAt < 0 ? modes : modes.slice(0, adaptiveAt + 1)
  readonly property var tailModes: adaptiveAt < 0 ? [] : modes.slice(adaptiveAt + 1)

  // A headset offers two ear choices and buds three; the list opens under the Ear detection row.
  readonly property var earChoices: Model.earChoices(pods.isHeadset)
  readonly property int earChoice: Model.earChoiceIndex(pods.earDetectionBehavior, pods.isHeadset)
  property bool earExpanded: false

  // Rebuilt whenever a section appears, so j and k never land on a hidden control.
  readonly property var cursorRows: {
    var rows = []
    if (!pods.hasAirPods) return rows
    for (let i = 0; i < modes.length; i++) {
      rows.push("mode:" + modes[i])
      // The slider sits right under Adaptive, so the cursor reaches it there too.
      if (modes[i] === Model.NOISE_ADAPTIVE && adaptiveVisible) rows.push("adaptive")
    }
    if (caVisible) rows.push("ca")
    if (oneBudVisible) rows.push("onebud")
    if (earVisible) {
      rows.push("ear")
      if (earExpanded) for (let j = 0; j < earChoices.length; j++) rows.push("ear:" + j)
    }
    return rows
  }

  readonly property string cursorRow: cursorRows.length === 0
    ? ""
    : cursorRows[Math.max(0, Math.min(cursorIndex, cursorRows.length - 1))]

  function inkColor(ink): color {
    return Qt.rgba(ink.r, ink.g, ink.b, ink.a)
  }

  function rowHasCursor(name) {
    return cursorActive && cursorRow === name
  }

  function moveCursor(dy) {
    cursorActive = true
    if (cursorRows.length === 0) return
    cursorIndex = Math.max(0, Math.min(cursorRows.length - 1, cursorIndex + dy))
  }

  function nudgeCursor(dx) {
    if (cursorRow === "adaptive") pods.setAdaptiveNoiseLevel(pods.adaptiveNoiseLevel + dx * adaptiveStepPercent)
  }

  function activateCursor() {
    var name = cursorRow
    if (name.indexOf("mode:") === 0) pods.setNoiseMode(parseInt(name.substring(5), 10))
    else if (name === "ca") pods.setConversationalAwareness(!pods.conversationalAwareness)
    else if (name === "onebud") pods.setOneBudANC(!pods.oneBudANC)
    else if (name === "ear") earExpanded = !earExpanded
    else if (name.indexOf("ear:") === 0) chooseEar(parseInt(name.substring(4), 10))
  }

  function chooseEar(index) {
    if (index >= 0 && index < earChoices.length) pods.setEarDetectionBehavior(earChoices[index].sets)
  }

  function focusRow(name) {
    var at = cursorRows.indexOf(name)
    if (at < 0) return
    cursorFromKeyboard = false
    cursorActive = true
    cursorIndex = at
  }

  // A scroll moves rows under a still pointer, so only a pointer that moved, or a press, takes the cursor.
  function pointAt(row, mouse) {
    if (mouse && !pointerGate.moved(row, mouse)) return
    focusRow(row.rowName)
  }

  function scrollRowIntoView(row: CursorSurface) {
    if (!cursorFromKeyboard) return
    Qt.callLater(function () {
      if (!root.opened || !root.cursorFromKeyboard || !root.panelContent || !row || !row.visible || !row.hasCursor) return
      const flick = root.panelContent.flick
      const margin = Style.spacing.md
      const top = row.mapToItem(flick.contentItem, 0, 0).y
      const bottom = top + row.height
      const maxY = Math.max(0, flick.contentHeight - flick.height)
      if (top < flick.contentY + margin) flick.contentY = Math.max(0, top - margin)
      else if (bottom > flick.contentY + flick.height - margin)
        flick.contentY = Math.min(maxY, bottom + margin - flick.height)
    })
  }

  visible: !hideWhenDisconnected || pods.hasAirPods || pods.hasBattery
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  onOpenedChanged: if (opened) {
    cursorActive = false
    earExpanded = false
    pointerGate.reset()
    cursorIndex = 0
    pods.refresh()
    Qt.callLater(function () {
      if (!root.opened || !root.panelContent) return
      root.panelContent.flick.contentY = 0
      root.panelContent.forceActiveFocus()
    })
  }

  PointerMoveGate {
    id: pointerGate
    referenceItem: root.panelContent
  }

  Service {
    id: pods
    settings: root.settings
  }

  Connections {
    target: pods
    // The stock button copies its tooltip on entry and hides it on a press, so a refusal that
    // lands while the pointer still rests on the mark is handed to the shared tooltip here.
    function onActionStatusChanged() {
      Qt.callLater(function () {
        if (root.bar && button.tooltipHovered) root.bar.showTooltip(button, root.barTooltip)
      })
    }
  }

  Commons.ShellIpc {
    target: root.ipcTarget
    function open(): void { root.open() }
    function close(): void { root.close() }
    function show(): void { root.open() }
    function hide(): void { root.close() }
    function toggle(): void { root.toggle() }
    function refresh(): string { pods.refresh(); return "ok" }
    function noise(): string { pods.cycleNoiseMode(); return "ok" }
    function status(): string { return Model.noiseModeName(pods.noiseMode) }
  }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    // The percent label takes the mark's ink, so dim and low read the same on both.
    foreground: root.inkColor(root.markInk)
    slotSize: Style.bar.iconSlot * (barMark.hasLabel ? 2 : 1)
    tooltipText: root.barTooltip
    // Drawn directly rather than via iconComponent: BarIconContent re-centers child bounds, which cancels device-pixel snapping.
    iconComponent: Component { Item {} }

    Item {
      id: barMark
      readonly property bool hasLabel: root.barPercent !== "" && !button.vertical
      readonly property real labelGap: Style.space(4)
      width: button.canvasSize + (hasLabel ? percentLabel.implicitWidth + labelGap : 0)
      height: button.canvasSize
      x: (button.width - width) / 2
      y: (button.height - height) / 2
      scale: button.pressScale

      Text {
        id: percentLabel
        visible: barMark.hasLabel
        textFormat: Text.PlainText
        text: barMark.hasLabel ? root.barPercent : ""
        font.family: button.fontFamily
        font.pixelSize: button.fontSize
        color: button.foreground
        y: (parent.height - height) / 2
          + (percentMetrics.descent - percentMetrics.ascent + percentMetrics.tightBoundingRect("0").height) / 2
        renderType: Text.NativeRendering
      }

      FontMetrics {
        id: percentMetrics
        font: percentLabel.font
      }

      AirPodsIcon {
        x: (barMark.hasLabel ? percentLabel.implicitWidth + barMark.labelGap : 0) + (button.canvasSize - width) / 2
        y: (parent.height - height) / 2
        iconSize: button.iconSize
        color: button.foreground
        variant: root.podsVariant
      }
    }
    onPressed: function (buttonCode) {
      if (buttonCode === Qt.RightButton) pods.cycleNoiseMode()
      else root.toggle()
    }
  }

  KeyboardPanel {
    id: panel
    anchorItem: button
    owner: root
    bar: root.bar
    open: root.opened
    focusTarget: panel.loadedContent
    contentWidth: panel.fittedContentWidth(Style.space(380))
    contentHeight: panel.fittedContentHeight(panel.loadedContentHeight)

    content: PanelContent {}
  }

  component PanelContent: PanelKeyCatcher {
    property alias flick: panelFlick
    implicitHeight: column.implicitHeight
    anchors.fill: parent
    onMoveRequested: function (dx, dy) {
      pointerGate.reset()
      root.cursorFromKeyboard = true
      if (!root.cursorActive) { root.cursorActive = true; return }
      if (dy !== 0) root.moveCursor(dy)
      else if (dx !== 0) root.nudgeCursor(dx)
    }
    onActivateRequested: if (root.cursorActive) root.activateCursor()
    onCloseRequested: root.close()
    onTabRequested: function (direction) { root.switchPanel(direction) }
    onTextKey: function (t) {
      var key = String(t).toLowerCase()
      if (key === "r") pods.refresh()
      else if (!pods.hasAirPods) return
      // The mode keys need no capability check of their own: setNoiseMode drops a mode this device does not have.
      else if (key === "o") pods.setNoiseMode(Model.NOISE_OFF)
      else if (key === "t") pods.setNoiseMode(Model.NOISE_TRANSPARENCY)
      else if (key === "n") pods.setNoiseMode(Model.NOISE_ANC)
      else if (key === "a") pods.setNoiseMode(Model.NOISE_ADAPTIVE)
      else if (key === "c" && pods.supportsConversationalAwareness) pods.setConversationalAwareness(!pods.conversationalAwareness)
      else if (key === "b" && pods.supportsOneBudANC) pods.setOneBudANC(!pods.oneBudANC)
      else if (key === "e" && root.earVisible) pods.cycleEarDetection()
    }

    Flickable {
      id: panelFlick
      anchors.fill: parent
      contentWidth: width
      contentHeight: column.implicitHeight
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      flickableDirection: Flickable.VerticalFlick
      interactive: contentHeight > height
      ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

      Column {
        id: column
        width: panelFlick.width
        spacing: Style.spacing.xxl

        RowLayout {
          width: parent.width
          spacing: Style.spacing.panelGap

          AirPodsIcon {
            // The larger size gives the wide buds enough height against a two-line title.
            iconSize: Style.font.displayLarge
            color: root.inkColor(pods.hasAirPods ? root.inks.hero : root.inks.quietHero)
            variant: root.podsVariant
          }

          ColumnLayout {
            Layout.fillWidth: true
            spacing: Style.spacing.xxs

            Text {
              Layout.fillWidth: true
              textFormat: Text.PlainText
              text: pods.modelName || pods.deviceName || "AirPods"
              color: root.foreground
              font.family: root.fontFamily
              font.pixelSize: Style.font.title
              font.bold: true
              elide: Text.ElideRight
            }

            Text {
              id: phrase
              Layout.fillWidth: true
              textFormat: Text.PlainText
              text: (pods.micCue !== "" ? pods.micCue
                : pods.hasAirPods ? root.heroPhraseText
                : pods.schemaUnsupported ? "Unsupported status schema"
                : pods.daemonReachable ? Model.NOT_CONNECTED_TEXT
                : Model.DAEMON_DOWN_TEXT).toUpperCase()
              color: root.quiet
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
              font.bold: true
              font.letterSpacing: root.phraseTracking
              elide: Text.ElideRight
            }
          }
        }

        Text {
          textFormat: Text.PlainText
          // A command failure gets its own field, or the next status read wipes it unread.
          visible: pods.actionStatus !== "" || (pods.lastError !== "" && pods.daemonReachable)
          width: parent.width
          text: pods.actionStatus !== "" ? pods.actionStatus : pods.lastError
          color: root.urgent
          font.family: root.fontFamily
          font.pixelSize: Style.font.bodySmall
          wrapMode: Text.WordWrap
        }

        Column {
          visible: pods.hasBattery
          width: parent.width
          spacing: Style.spacing.xl

          PanelSectionHeader {
            text: Model.LABEL_BATTERY.toUpperCase()
            foreground: root.foreground
            fontFamily: root.fontFamily
          }

          Column {
            width: parent.width
            spacing: Style.spacing.md

            // A Max has one battery and no case, so the pod trio would draw two dashes and a phantom case.
            PodRow {
              colors: root.rowColors
              visible: pods.isHeadset
              width: parent.width
              label: Model.LABEL_HEADPHONES
              pod: ({ level: pods.headsetBattery.level, charging: pods.headsetBattery.charging, inEar: false })
            }
            PodRow { colors: root.rowColors; visible: !pods.isHeadset; width: parent.width; label: Model.LABEL_LEFT; pod: pods.leftPod }
            PodRow { colors: root.rowColors; visible: !pods.isHeadset; width: parent.width; label: Model.LABEL_RIGHT; pod: pods.rightPod }
            PodRow {
              colors: root.rowColors
              visible: !pods.isHeadset
              width: parent.width
              label: Model.LABEL_CASE
              pod: ({ level: pods.caseBattery.level, charging: pods.caseBattery.charging, inEar: false })
              meta: root.lidLabel
            }
          }
        }

        SectionRule {
          visible: pods.hasBattery && (root.modesVisible || root.caVisible || root.oneBudVisible || root.earVisible)
        }

        Column {
          visible: root.modesVisible
          width: parent.width
          spacing: Style.spacing.xl

          PanelSectionHeader {
            text: Model.LABEL_LISTENING_MODE.toUpperCase()
            foreground: root.foreground
            fontFamily: root.fontFamily
          }

          Column {
            width: parent.width
            spacing: Style.spacing.md

            Repeater {
              model: root.headModes
              ListeningRow {}
            }

            SliderRow {
              colors: root.rowColors
              hasCursor: root.rowHasCursor(rowName)
              onPointed: function (row, mouse) { root.pointAt(row, mouse) }
              onCursorEntered: function (row) { root.scrollRowIntoView(row) }
              noiseLevel: pods.adaptiveNoiseLevel
              stepPercent: root.adaptiveStepPercent
              onAdjusted: function (level) { pods.setAdaptiveNoiseLevel(level) }
              visible: root.adaptiveVisible
              width: parent.width
            }

            Repeater {
              model: root.tailModes
              ListeningRow {}
            }
          }
        }

        SectionRule {
          visible: (root.caVisible || root.oneBudVisible) && root.modesVisible
        }

        Column {
          visible: root.caVisible || root.oneBudVisible
          width: parent.width
          spacing: Style.spacing.md

          ToggleRow {
            colors: root.rowColors
            hasCursor: root.rowHasCursor(rowName)
            onPointed: function (row, mouse) { root.pointAt(row, mouse) }
            onCursorEntered: function (row) { root.scrollRowIntoView(row) }
            visible: root.caVisible
            width: parent.width
            rowName: "ca"
            label: Model.LABEL_CONVERSATION_AWARENESS
            caption: Model.CAPTION_CONVERSATION_AWARENESS
            checked: pods.conversationalAwareness
            onToggled: pods.setConversationalAwareness(!pods.conversationalAwareness)
          }

          ToggleRow {
            colors: root.rowColors
            hasCursor: root.rowHasCursor(rowName)
            onPointed: function (row, mouse) { root.pointAt(row, mouse) }
            onCursorEntered: function (row) { root.scrollRowIntoView(row) }
            visible: root.oneBudVisible
            width: parent.width
            rowName: "onebud"
            label: Model.LABEL_ONE_BUD_ANC
            caption: Model.CAPTION_ONE_BUD_ANC
            checked: pods.oneBudANC
            onToggled: pods.setOneBudANC(!pods.oneBudANC)
          }
        }

        SectionRule {
          visible: root.earVisible && (root.modesVisible || root.caVisible || root.oneBudVisible)
        }

        Column {
          visible: root.earVisible
          width: parent.width
          spacing: Style.spacing.md

          ValueRow {
            colors: root.rowColors
            hasCursor: root.rowHasCursor(rowName)
            onPointed: function (row, mouse) { root.pointAt(row, mouse) }
            onCursorEntered: function (row) { root.scrollRowIntoView(row) }
            width: parent.width
            rowName: "ear"
            onActivated: root.earExpanded = !root.earExpanded
            label: Model.LABEL_EAR_DETECTION
            value: Model.earDetectionName(pods.earDetectionBehavior, pods.isHeadset)
            expandable: true
            expanded: root.earExpanded
          }

          Repeater {
            model: root.earExpanded ? root.earChoices.length : 0
            ModeRow {
              colors: root.rowColors
              hasCursor: root.rowHasCursor(rowName)
              onPointed: function (row, mouse) { root.pointAt(row, mouse) }
              onCursorEntered: function (row) { root.scrollRowIntoView(row) }
              required property int index
              width: parent.width
              rowName: "ear:" + index
              mode: index
              label: root.earChoices[index].label
              selectedMode: root.earChoice
              onActivated: function (choice) { root.chooseEar(choice) }
            }
          }
        }

        Text {
          textFormat: Text.PlainText
          visible: root.guidanceVisible
          width: parent.width
          text: pods.advertHint
            ? "The case battery cannot show while the AirPods are away, because BlueZ is not serving its advertisement monitor. See \"BlueZ experimental features\" in the README."
            : pods.daemonReachable
            ? "Open the case or connect your AirPods to see battery and listening controls."
            : Model.DAEMON_DOWN_GUIDANCE
          color: root.quiet
          font.family: root.fontFamily
          font.pixelSize: Style.font.bodySmall
          wrapMode: Text.WordWrap
          horizontalAlignment: Text.AlignHCenter
        }
      }
    }

    Timer {
      interval: root.phraseIntervalMs
      running: root.opened && pods.hasAirPods && pods.micCue === ""
      repeat: true
      onTriggered: phraseSwap.restart()
    }

    SequentialAnimation {
      id: phraseSwap
      NumberAnimation {
        target: phrase; property: "opacity"
        to: root.inks.phraseOpacity; duration: Style.duration(180); easing.type: Easing.OutQuad
      }
      ScriptAction {
        script: root.phraseIndex = (root.phraseIndex + 1) % root.activePhrases.length
      }
      NumberAnimation {
        target: phrase; property: "opacity"
        to: 1; duration: Style.duration(260); easing.type: Easing.InQuad
      }
    }
  }

  component ListeningRow: ModeRow {
    required property var modelData
    colors: root.rowColors
    hasCursor: root.rowHasCursor(rowName)
    onPointed: function (row, mouse) { root.pointAt(row, mouse) }
    onCursorEntered: function (row) { root.scrollRowIntoView(row) }
    width: parent ? parent.width : 0
    mode: modelData
    selectedMode: pods.noiseMode
    onActivated: function (mode) { pods.setNoiseMode(mode) }
  }

  component SectionRule: PanelSeparator {
    foreground: root.separator
    strength: root.separator.a
  }
}
