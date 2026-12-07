import QtQuick
import QtQuick.Window
// A full-screen picture behind the window under test.
Window {
    visible: true
    visibility: Window.FullScreen
    color: "black"
    Image {
        anchors.fill: parent
        source: "file://" + Qt.application.arguments[Qt.application.arguments.length - 1]
        fillMode: Image.PreserveAspectCrop
    }
}
