import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.components as PlasmaComponents3
import org.kde.kirigami as Kirigami
import "PodsModel.js" as PodsModel

MouseArea {
    id: compact

    required property var applet

    readonly property bool vertical: Plasmoid.formFactor === PlasmaCore.Types.Vertical
    // The system tray draws a heading for its applets and can give them rectangular slots.
    readonly property bool inTray: (Plasmoid.containmentDisplayHints & PlasmaCore.Types.ContainmentDrawsPlasmoidHeading) !== 0
    readonly property bool showPercent: !vertical && !inTray && compact.applet.battery.text !== ""
    readonly property bool dimmed: !compact.applet.daemonUp || !compact.applet.status.connected
    readonly property int iconSize: inTray
        ? Kirigami.Units.iconSizes.roundedIconSize(Math.min(width, height))
        : (vertical ? width : height)
    property int wheelDelta: 0
    property bool wasExpanded: false

    Layout.minimumWidth: vertical ? -1 : content.implicitWidth
    Layout.minimumHeight: vertical ? content.implicitHeight : -1
    implicitWidth: content.implicitWidth
    implicitHeight: content.implicitHeight

    acceptedButtons: Qt.LeftButton | Qt.MiddleButton
    hoverEnabled: true

    onPressed: (mouse) => {
        if (mouse.button === Qt.LeftButton) wasExpanded = compact.applet.expanded
    }
    onClicked: (mouse) => {
        if (mouse.button === Qt.MiddleButton) compact.applet.cycleMode()
        else compact.applet.expanded = !wasExpanded
    }
    onWheel: (wheel) => {
        const move = PodsModel.wheelSteps(wheelDelta, wheel.angleDelta.x, wheel.angleDelta.y, wheel.inverted)
        wheelDelta = move.remainder
        if (move.steps === 0) return
        compact.applet.stepAdaptive(move.steps)
    }

    Accessible.role: Accessible.Button
    Accessible.name: compact.applet.toolTipMainText
    Accessible.description: compact.applet.toolTipSubText

    RowLayout {
        id: content
        anchors.fill: parent
        spacing: Kirigami.Units.smallSpacing

        Kirigami.Icon {
            Layout.preferredWidth: compact.iconSize
            Layout.preferredHeight: compact.iconSize
            Layout.alignment: Qt.AlignCenter
            source: Plasmoid.icon
            fallback: "audio-headphones-symbolic"
            active: compact.containsMouse
            opacity: compact.dimmed ? 0.5 : 1
        }

        PlasmaComponents3.Label {
            Layout.alignment: Qt.AlignVCenter
            Layout.rightMargin: Kirigami.Units.smallSpacing
            visible: compact.showPercent
            text: compact.applet.battery.text
            textFormat: Text.PlainText
            font.features: { "tnum": 1 }
            color: compact.applet.battery.low ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
            opacity: compact.dimmed && !compact.applet.battery.low ? 0.6 : 1
        }
    }
}
