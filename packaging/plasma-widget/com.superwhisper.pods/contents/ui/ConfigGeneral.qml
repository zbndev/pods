import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM

KCM.SimpleKCM {
    property alias cfg_pollSeconds: pollSeconds.value
    property int cfg_pollSecondsDefault: 5
    property alias cfg_hideWhenDisconnected: hideWhenDisconnected.checked
    property bool cfg_hideWhenDisconnectedDefault: false

    Kirigami.FormLayout {
        QQC2.SpinBox {
            id: pollSeconds
            Kirigami.FormData.label: "Read status every:"
            from: 1
            to: 60
            textFromValue: (value) => value === 1 ? "1 second" : value + " seconds"
            valueFromText: (text) => parseInt(text, 10)
        }

        QQC2.CheckBox {
            id: hideWhenDisconnected
            text: "Hide when AirPods are not connected"
        }
    }
}
