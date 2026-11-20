import QtQuick
import Hyprshell
import QtQuick.Window
import Hyprshell.Backend

// The application window.
//
// An ordinary Qt toplevel, which is the point of being a separate program:
// the compositor tiles it, focuses it and applies window rules like any
// other application, and a drag out of it goes through the normal Wayland
// data-device rather than a layer-shell surface, which is not a drag source.
//
// The decoration is the designed title bar rather than the compositor's —
// main.cpp asks Qt not to draw one of its own — so moving and maximising go
// through startSystemMove() and the window's visibility.
Window {
    id: win

    width: 1100
    height: 700
    minimumWidth: 640
    minimumHeight: 420
    // Neither a portal backend nor a --pick run has a browser window:
    // both exist to put up one dialog and answer it.
    visible: !portalOnly && !Picker.wanted
    title: !files || files.cwd === "" ? "Files"
                                      : "Files — " + FilesService.pretty(files.cwd)
    color: "transparent"

    // The host contract FilesFrame reads. In an application the window
    // manager owns the geometry, so this is the tiled case throughout and
    // the frame simply fills what it is given.
    readonly property bool tiled: true
    readonly property bool maximised: win.visibility === Window.Maximized
    readonly property real normalWidth: win.width
    readonly property real normalHeight: win.height
    readonly property real workTop: 0
    readonly property real workBottom: win.height
    function moveTo(x, y) { win.startSystemMove(); }
    function toggleMaximised() {
        win.visibility = win.maximised ? Window.Windowed : Window.Maximized;
    }
    function minimise() { win.visibility = Window.Minimized; }
    function close() { Qt.quit(); }

    // ── tabs ──────────────────────────────────────────────────────────────
    // Each tab is a Files object (a folder, its history, selection and view); the frame is
    // pointed at the one shown. Closing the last one closes the window.
    property var tabs: []
    property int tabAt: 0
    // The shown tab's state.
    property var files: null

    Component { id: tabComponent; Files {} }

    function selectTab(i) {
        if (i < 0 || i >= win.tabs.length) return;
        win.tabAt = i;
        win.files = win.tabs[i];
    }
    function newTab(path) {
        const f = tabComponent.createObject(win);
        if (!f) return;
        f.go(path && path !== "" ? path : FilesService.home);
        win.tabs = win.tabs.concat([f]);
        win.selectTab(win.tabs.length - 1);
    }
    function closeTab(i) {
        if (win.tabs.length <= 1) { Qt.quit(); return; }
        const gone = win.tabs[i];
        const t = win.tabs.slice();
        t.splice(i, 1);
        let at = win.tabAt;
        if (i < at) at -= 1;
        at = Math.max(0, Math.min(at, t.length - 1));
        win.tabs = t;
        win.selectTab(at);
        gone.destroy();
    }
    function stepTab(d) {
        const n = win.tabs.length;
        if (n > 1) win.selectTab((win.tabAt + d + n) % n);
    }

    // "Show in file manager", from anywhere on the desktop. Several paths
    // at once is legal and means several windows to a real file manager;
    // this one window takes the first and ignores the rest, which is
    // honest about what it can do rather than opening one and pretending.
    Connections {
        target: FileManager1
        function onShowFolders(paths) {
            if (paths.length > 0 && win.files) { win.files.reveal(paths[0], true); win.requestActivate(); }
        }
        function onShowItems(paths) {
            if (paths.length > 0 && win.files) { win.files.reveal(paths[0], false); win.requestActivate(); }
        }
        function onShowItemProperties(paths) {
            if (paths.length === 0 || !win.files) return;
            win.files.reveal(paths[0], false);
            win.requestActivate();
            // The sheet needs the entry, which only exists once the
            // listing has come back.
            win.files.pendingProperties = win.files.svc.basename(paths[0]);
        }
    }

    // Dialogs asked for over the portal. One window each, keyed by the
    // token the portal handed us, because a browser downloading two things
    // at once asks twice and neither answer may go to the wrong caller.
    Component {
        id: dialogComponent
        FileDialog {}
    }

    // `hyprshell-files --pick`. The same dialog the portal puts up, asked
    // for on a command line, answering on stdout — see src/pick.h for why
    // that door exists.
    Component.onCompleted: {
        // The first tab: `startPath` is set from the command line, so opening a folder from
        // another application lands in that folder.
        win.newTab(startPath && startPath !== "" ? startPath : FilesService.home);
        if (!Picker.wanted) return;
        const r = Picker.request;
        const dlg = dialogComponent.createObject(null, {
            token: "pick", mode: r.mode, startFolder: r.startFolder,
            suggestedName: r.suggestedName, multiple: r.multiple,
            directory: r.directory, filters: r.filters
        });
        if (!dlg) { Picker.finish([]); return; }
        dlg.chosen.connect(function (t, paths) { Picker.finish(paths); });
    }

    Connections {
        target: Portal
        function onDialogRequested(token, mode, title, appId, startFolder,
                                   suggestedName, multiple, directory, filters) {
            const dlg = dialogComponent.createObject(null, {
                token: token, mode: mode, startFolder: startFolder,
                suggestedName: suggestedName, multiple: multiple,
                directory: directory, filters: filters
            });
            if (!dlg) { Portal.finish(token, []); return; }
            dlg.chosen.connect(function (t, paths) { Portal.finish(t, paths); });
        }
    }

    Loader {
        anchors.fill: parent
        active: win.files !== null
        sourceComponent: FilesFrame {
            host: win
            app: win.files
        }
    }
}
