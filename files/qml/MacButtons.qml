import QtQuick

// The window's buttons as a Mac has them — three dots at the left that show
// what they do when the pointer is over any of them — in the shell's own
// colours rather than a traffic light's: close in the accent, the other two
// in quiet greys. Shown when Settings puts the buttons at the left
// (Appearance.macButtons); the frames draw their usual three at the right
// otherwise. `host` is the window's host object (minimise, toggleMaximised,
// close), as the usual buttons take.
Item {
    id: root
    property var host
    // Where the window's own content may start: the dots and a little air.
    readonly property real reserved: 14 + 58 + 16
    visible: Appearance.macButtons
    width: 58
    height: 30

    readonly property bool over: area.containsMouse

    Repeater {
        model: [
            { glyph: "x",      act: () => root.host.close(),            colour: Appearance.accent, ink: Appearance.inkOnAccent },
            { glyph: "minus",  act: () => root.host.minimise(),         colour: Appearance.ink2,  ink: Appearance.ground },
            { glyph: "square", act: () => root.host.toggleMaximised(),  colour: Appearance.ink3,  ink: Appearance.ground }
        ]
        Rectangle {
            required property var modelData
            required property int index
            x: index * 22
            anchors.verticalCenter: parent.verticalCenter
            width: 14
            height: 14
            radius: 7
            color: modelData.colour
            border.width: 1
            border.color: Appearance.edge
            MonoIcon {
                anchors.centerIn: parent
                visible: root.over
                name: parent.modelData.glyph
                size: 8
                inkColor: parent.modelData.ink
                monochrome: true
            }
        }
    }

    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: mouse => {
            if (mouse.x < 18) root.host.close();
            else if (mouse.x < 40) root.host.minimise();
            else root.host.toggleMaximised();
        }
    }
}
