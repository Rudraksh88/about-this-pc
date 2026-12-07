import QtQuick
import QtQuick.Window
// A small window that takes focus, so the window under test goes inactive.
Window { visible: true; width: 300; height: 200; x: 1300; y: 700; color: "#203040"; title: "focus thief" }
