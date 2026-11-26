pragma Singleton
import QtQuick
import Hyprshell.Backend

// The file manager's engine.
//
// Listing is `find`, and everything that *changes* the disk is `gio` — the
// same GIO/GVfs that Nautilus is built on. That split is deliberate:
//
//   Listing wants a format that cannot be misread. `find -printf ... \0`
//   gives NUL-terminated records with the name last, so a file called
//   "we\nird.txt" survives. `gio list` cannot express that name at all —
//   it prints it across two lines, and a line-based reader silently invents
//   two files that do not exist.
//
//   Acting wants GIO where GIO is actually better. `gio trash` is the real
//   freedesktop trash, restorable from any file manager, where `rm` is gone
//   forever, and `gio monitor` is the change feed. Copy and move are cp and
//   mv instead — see the note above them for why. Either way paths go as
//   their own argv entries, so nothing is parsed and nothing can be mangled.
//
// Nothing here holds the current directory: a window does, because there can
// be more than one. This is stateless apart from the clipboard.
QtObject {
    id: root

    // What a cut or copy left for the next paste.
    // { paths: [...], cut: bool }
    property var clipboard: ({ paths: [], cut: false })
    readonly property bool hasClipboard: (clipboard.paths || []).length > 0

    // The last thing that went wrong, for the window's status line. gio is
    // specific — "Permission denied", "No space left on device" — and a file
    // manager that silently fails to copy is worse than no file manager.
    property string lastError: ""

    readonly property string home: Sys.home()

    // ── settings ──────────────────────────────────────────────────────────
    // The file manager's own, kept beside the application rather than in
    // the shell's theme.json, which this only ever reads.
    readonly property string settingsPath:
        Sys.configDir() + "/hyprshell-files/settings.json"

    property var prefs: ({})
    property bool loadingPrefs: false

    function pref(key, fallback) {
        const v = root.prefs[key];
        return v === undefined ? fallback : v;
    }

    function setPref(key, value) {
        if (root.loadingPrefs) return;
        const next = {};
        for (const k in root.prefs) next[k] = root.prefs[k];
        next[key] = value;
        root.prefs = next;
        Sys.writeFile(root.settingsPath, JSON.stringify(next, null, 2) + "\n");
    }

    // Plain properties filled from the file once, not bindings on it: a
    // binding to pref() would depend on `prefs`, and saving replaces
    // `prefs`, so each change would feed itself.
    property string view: "grid"
    property string sortBy: "name"
    property bool sortReverse: false
    property bool showHidden: false
    property int iconSize: 100
    property string bookmarksRaw: ""
    // Empty means "work it out": the shell's own terminal if it is
    // installed, then $TERMINAL, then whatever else is about. Set it to a
    // name in settings.json to pin it to one.
    property string terminal: ""
    // Break a date-sorted listing into Today / Yesterday / … the way
    // Windows Explorer does. Only applies when sorting by date.
    property bool groupByDate: true

    // Downloads keeps its own sort, as Windows 11's does: newest first and
    // broken into date groups, while every other folder stays A to Z.
    // Changed while in Downloads, it changes only Downloads'; the global
    // sort above is everywhere else's.
    property string downloadsDir: ""
    property string dlSortBy: "modified"
    property bool dlSortReverse: true
    property bool dlGroup: true
    onDlSortByChanged:      setPref("downloadsSortBy", dlSortBy)
    onDlSortReverseChanged: setPref("downloadsSortReverse", dlSortReverse)
    onDlGroupChanged:       setPref("downloadsGroupByDate", dlGroup)
    function isDownloads(path) {
        return root.downloadsDir !== "" && String(path || "").replace(/\/+$/, "") === root.downloadsDir.replace(/\/+$/, "");
    }
    function sortByFor(path) { return isDownloads(path) ? root.dlSortBy : root.sortBy; }
    function sortReverseFor(path) { return isDownloads(path) ? root.dlSortReverse : root.sortReverse; }
    function groupFor(path) { return isDownloads(path) ? root.dlGroup : root.groupByDate; }
    // Clicking a column: the same column again turns the order round;
    // a new one starts the way Explorer starts it — names A to Z, sizes
    // and dates largest and newest first.
    function sortColumn(path, key) {
        const by = sortByFor(path), rev = sortReverseFor(path);
        const next = by === key ? !rev : (key === "modified" || key === "size");
        if (isDownloads(path)) { root.dlSortBy = key; root.dlSortReverse = next; }
        else { root.sortBy = key; root.sortReverse = next; }
    }
    function setGroup(path, on) {
        if (isDownloads(path)) root.dlGroup = on; else root.groupByDate = on;
    }

    // The list view's column widths, dragged by their dividers. Name takes
    // whatever is left, so it is not stored: widening Size narrows Name,
    // which is what dragging a divider means.
    property int sizeWidth: 96
    property int typeWidth: 116
    property int timeWidth: 104

    onViewChanged:         setPref("view", view)
    onSortByChanged:       setPref("sortBy", sortBy)
    onSortReverseChanged:  setPref("sortReverse", sortReverse)
    onShowHiddenChanged:   setPref("showHidden", showHidden)
    onIconSizeChanged:     setPref("iconSize", iconSize)
    onBookmarksRawChanged: setPref("bookmarks", bookmarksRaw)
    onGroupByDateChanged:  setPref("groupByDate", groupByDate)
    onSizeWidthChanged:    setPref("sizeWidth", sizeWidth)
    onTypeWidthChanged:    setPref("typeWidth", typeWidth)
    onTimeWidthChanged:    setPref("timeWidth", timeWidth)

    function loadPrefs() {
        const text = Sys.readFile(root.settingsPath);
        let p = {};
        if (text) { try { p = JSON.parse(text) || {}; } catch (e) { p = {}; } }
        root.prefs = p;
        root.loadingPrefs = true;
        root.view = pref("view", "grid");
        root.sortBy = pref("sortBy", "name");
        root.sortReverse = pref("sortReverse", false);
        root.showHidden = pref("showHidden", false);
        root.iconSize = pref("iconSize", 100);
        root.bookmarksRaw = pref("bookmarks", "");
        root.terminal = pref("terminal", "");
        root.groupByDate = pref("groupByDate", true);
        root.dlSortBy = pref("downloadsSortBy", "modified");
        root.dlSortReverse = pref("downloadsSortReverse", true);
        root.dlGroup = pref("downloadsGroupByDate", true);
        root.sizeWidth = pref("sizeWidth", 96);
        root.typeWidth = pref("typeWidth", 116);
        root.timeWidth = pref("timeWidth", 104);
        root.loadingPrefs = false;
    }

    // ── listing ───────────────────────────────────────────────────────────
    // One record per entry: type, dereferenced type, size, mtime, name.
    // The name is last because it is the only field that can contain a tab,
    // and records are NUL-separated because it can contain a newline too.
    // `--` and a leading ./ are not optional: a directory named "-delete"
    // would otherwise be read by find as an option.
    function listCommand(path) {
        // The folder's `.hidden` after the listing, behind a record no
        // listing can make ("//hidden": a name has no slash): the names in
        // it are hidden as a dotfile is — the convention Nautilus and
        // Dolphin keep, so what's hidden in one stays hidden in the others.
        return ["sh", "-c",
                'find "$1" -mindepth 1 -maxdepth 1 -printf "$2"; r=$?; '
                + "printf '%s\\0' //hidden; cat -- \"$1/.hidden\" 2>/dev/null; exit $r",
                "list", path,
                // Backslash-t and backslash-zero as literal two-character
                // escapes, which `find` expands itself. They cannot be real
                // control characters here: argv strings are NUL-terminated,
                // so a real NUL cannot be passed to a process at all, and
                // execve would reject the call.
                // %m is the octal mode, which is how a downloaded binary
                // gets told apart from a document with no suffix.
                "%y\\t%Y\\t%s\\t%T@\\t%m\\t%f\\0"];
    }

    function parseListing(text) {
        const out = [];
        const all = String(text || "");
        const cut = all.indexOf("//hidden\0");
        const listing = cut >= 0 ? all.slice(0, cut) : all;
        // The names in the folder's .hidden, one a line.
        const listed = {};
        if (cut >= 0)
            for (const line of all.slice(cut + 9).split("\n"))
                if (line.trim() !== "") listed[line.replace(/\r$/, "")] = true;
        for (const rec of listing.split("\0")) {
            if (!rec) continue;
            const f = rec.split("\t");
            if (f.length < 6) continue;
            // Everything after the fifth tab is the name, tabs and all.
            const name = f.slice(5).join("\t");
            if (!name || name === "." || name === "..") continue;
            const kind = f[0] === "l" ? f[1] : f[0];
            out.push({
                name: name,
                hidden: name.charAt(0) === "." || listed[name] === true,
                // Why: "dot" (its name) or "list" (the folder's .hidden),
                // which is what Hide and Unhide can change.
                hiddenBy: name.charAt(0) === "." ? "dot" : listed[name] === true ? "list" : "",
                dir: kind === "d",
                link: f[0] === "l",
                // A symlink whose target is gone: `find` reports its type as
                // the letter it could not resolve rather than d or f.
                broken: f[0] === "l" && f[1] !== "d" && f[1] !== "f",
                size: parseInt(f[2], 10) || 0,
                mtime: parseFloat(f[3]) || 0,
                // Any of the three execute bits. `find`'s %m is octal, so
                // parseInt needs telling: base 10 would read 755 as seven
                // hundred and fifty-five and get the bits wrong.
                exec: ((parseInt(f[4], 8) || 0) & 0o111) !== 0
            });
        }
        return out;
    }

    // ── a file dialog's filters ──────────────────────────────────────────
    //
    // A caller says what it will accept in two shapes: globs ("*.png") and
    // MIME types ("image/jpeg", "image/*"). Globs are translated straight
    // to a regular expression. MIME types are resolved through the tables
    // below, because a `find` listing carries no types and asking the
    // system per file would be a subprocess a row.
    //
    // A type the tables do not know matches *everything* rather than
    // nothing. A dialog that hides the file someone came to attach is a
    // worse failure than one showing a few it will not take, and the
    // second is recoverable where the first looks like the file is gone.

    readonly property var mimeExts: ({
        "image/png": ["png"], "image/jpeg": ["jpg", "jpeg"], "image/gif": ["gif"],
        "image/webp": ["webp"], "image/svg+xml": ["svg"], "image/bmp": ["bmp"],
        "image/avif": ["avif"], "image/tiff": ["tiff", "tif"],
        "image/x-icon": ["ico"], "image/vnd.microsoft.icon": ["ico"],
        "application/pdf": ["pdf"], "application/json": ["json"],
        "application/zip": ["zip"], "application/gzip": ["gz", "tgz"],
        "application/x-tar": ["tar"], "application/epub+zip": ["epub"],
        "text/plain": ["txt", "log", "md"], "text/csv": ["csv"],
        "text/html": ["html", "htm"], "text/markdown": ["md"],
        "audio/mpeg": ["mp3"], "audio/flac": ["flac"],
        "audio/ogg": ["ogg", "opus"], "audio/wav": ["wav"], "audio/mp4": ["m4a"],
        "video/mp4": ["mp4"], "video/x-matroska": ["mkv"],
        "video/webm": ["webm"], "video/quicktime": ["mov"]
    })

    // For "image/*" and the like.
    readonly property var mimeGroups: ({
        image: ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico",
                "avif", "tiff", "tif"],
        audio: ["mp3", "flac", "ogg", "opus", "wav", "m4a", "aac"],
        video: ["mp4", "mkv", "webm", "mov", "avi"],
        text: ["txt", "md", "log", "csv", "html", "htm", "json", "xml",
               "yaml", "yml", "toml", "ini", "conf"]
    })

    // The suffixes a MIME pattern stands for, or null when it stands for
    // something this does not know.
    // From the system's MIME database (Sys.mimeSuffixes) first, which
    // knows every type and the ones that count as it; the table above is
    // only the fallback for a type that database doesn't have. Remembered,
    // since the list is filtered again on every change to the folder.
    property var mimeCache: ({})
    function mimeSuffixes(type) {
        const t = String(type).toLowerCase();
        if (root.mimeCache[t] !== undefined) return root.mimeCache[t];
        let found = null;
        try {
            const db = Sys.mimeSuffixes(t);
            if (db && db.length > 0) found = Array.from(db);
        } catch (e) { found = null; }
        if (found === null) found = root.mimeTable(t);
        root.mimeCache[t] = found;
        return found;
    }
    function mimeTable(t) {
        if (root.mimeExts[t] !== undefined) return root.mimeExts[t];
        const slash = t.indexOf("/");
        if (slash > 0 && t.slice(slash + 1) === "*") {
            const g = root.mimeGroups[t.slice(0, slash)];
            if (g !== undefined) return g;
        }
        return null;
    }

    // Turns a list of patterns into a test on a name, or null for "no
    // restriction" — which is what an empty list, a "*" and an unknown
    // MIME type all mean.
    function matcher(patterns) {
        if (!patterns || patterns.length === 0) return null;
        const res = [];
        for (const raw of patterns) {
            const p = String(raw || "").trim();
            if (p === "" || p === "*" || p === "*.*") return null;
            if (p.indexOf("/") >= 0) {
                const exts = root.mimeSuffixes(p);
                if (exts === null) return null;
                for (const e of exts)
                    res.push(new RegExp("\\." + String(e).replace(/[.\\+^$|()\[\]{}*?]/g, "\\$&") + "$", "i"));
                continue;
            }
            res.push(root.globRe(p));
        }
        if (res.length === 0) return null;
        return name => res.some(re => re.test(name));
    }

    // A glob as a regular expression. Everything a regex would read as
    // syntax is escaped first, so "file(1).*" cannot become a group — except
    // a character class, "[aA]", which a glob has too: GTK and Firefox write
    // a case-insensitive filter that way ("*.[pP][nG][gG]"), so reading the
    // brackets as plain characters matched nothing at all.
    function globRe(glob) {
        const g = Array.from(String(glob));
        let out = "";
        for (let i = 0; i < g.length; i++) {
            const ch = g[i];
            if (ch === "*") out += ".*";
            else if (ch === "?") out += ".";
            else if (ch === "[") {
                // Up to the ] that closes it (a ] straight after the [ or its ! belongs to it).
                let j = i + 1;
                if (g[j] === "!" || g[j] === "^") j++;
                if (g[j] === "]") j++;
                while (j < g.length && g[j] !== "]") j++;
                if (j >= g.length) { out += "\\["; continue; }
                let body = g.slice(i + 1, j);
                let neg = false;
                if (body[0] === "!" || body[0] === "^") { neg = true; body = body.slice(1); }
                const inner = body.map(c => (c === "\\" || c === "]" || c === "[" || c === "^") ? "\\" + c : c).join("");
                out += "[" + (neg ? "^" : "") + inner + "]";
                i = j;
            }
            else out += ch.replace(/[.\\+^$|()\[\]{}]/g, "\\$&");
        }
        return new RegExp("^" + out + "$", "i");
    }

    // Comparing two names the way a person reads them, so "file2" comes
    // before "file10".
    //
    // Not localeCompare(a, b, {numeric: true}): Qt's JS engine accepts that
    // third argument and ignores it, falling back to a plain string
    // compare — which is why a folder of hyprshell(1)…(20).bundle sorted
    // (1), (10), (11), … (2), (20). It fails silently, so nothing said so.
    //
    // Each name is walked in runs of digits and non-digits: two digit runs
    // compare as numbers, anything else compares as text, case-insensitively
    // first so "Apple" and "apple" land together rather than all capitals
    // sorting ahead of all lower case.
    function compareNames(a, b) {
        const re = /(\d+|\D+)/g;
        const A = String(a).match(re) || [];
        const B = String(b).match(re) || [];
        const n = Math.min(A.length, B.length);
        for (let i = 0; i < n; i++) {
            const x = A[i], y = B[i];
            const xd = x.charCodeAt(0) >= 48 && x.charCodeAt(0) <= 57;
            const yd = y.charCodeAt(0) >= 48 && y.charCodeAt(0) <= 57;
            if (xd && yd) {
                // Compare as numbers, and when they are equal let the
                // shorter run win so "01" sorts before "1".
                const nx = parseInt(x, 10), ny = parseInt(y, 10);
                if (nx !== ny) return nx < ny ? -1 : 1;
                // Equal numbers, different spellings: the padded one first,
                // which is what `ls -v` and `sort -V` both do — 01 before 1,
                // 010 before 10.
                if (x.length !== y.length) return x.length > y.length ? -1 : 1;
            } else {
                const lx = x.toLowerCase(), ly = y.toLowerCase();
                if (lx !== ly) return lx < ly ? -1 : 1;
                if (x !== y) return x < y ? -1 : 1;
            }
        }
        if (A.length !== B.length) return A.length < B.length ? -1 : 1;
        return 0;
    }

    // Directories first, then by name, the way every file manager does it.
    //
    // Broken into date groups (`grouped`, sorting by date), each group is
    // its own little listing: the groups in date order, and inside each its
    // folders first, A to Z, then its files by date. A folder is filed under
    // when it last changed, like everything else, rather than all of them
    // being lifted out into a block of their own above the dates.
    readonly property var dateGroups: ["Today", "Yesterday", "Earlier this week", "Last week",
                                       "Earlier this month", "Last month", "Earlier this year",
                                       "A long time ago", "Unknown"]
    function sortEntries(list, by, reverse, grouped) {
        const dir = reverse ? -1 : 1;
        const sorted = (list || []).slice();
        if (grouped && by === "modified") {
            // Newest first puts Today on top; oldest first, Older.
            const rank = e => {
                const r = root.dateGroups.indexOf(root.dateGroup(e.mtime));
                return reverse ? r : -r;
            };
            const keyed = sorted.map(e => ({ e: e, g: rank(e) }));
            keyed.sort((x, y) => {
                const a = x.e, b = y.e;
                if (x.g !== y.g) return x.g - y.g;
                if (a.dir !== b.dir) return a.dir ? -1 : 1;
                return ((a.mtime - b.mtime) || root.compareNames(a.name, b.name)) * dir;
            });
            return keyed.map(k => k.e);
        }
        sorted.sort((a, b) => {
            if (a.dir !== b.dir) return a.dir ? -1 : 1;
            let r = 0;
            if (by === "size") r = a.size - b.size;
            else if (by === "modified") r = a.mtime - b.mtime;
            else if (by === "type") r = root.compareNames(root.typeLabel(a), root.typeLabel(b));
            if (r === 0) r = root.compareNames(a.name, b.name);
            return r * dir;
        });
        return sorted;
    }

    // ── grouping by when things changed ───────────────────────────────────
    // Sorting a Downloads folder by date gives you the right order and no
    // shape: forty rows of timestamps read as forty rows of timestamps.
    // Windows Explorer's answer is to break them into Today, Yesterday and
    // so on, which turns the column into something you can skim, so this
    // does the same.
    //
    // The boundaries are local midnights rather than "24 hours ago": a file
    // from 11pm last night is Yesterday at 9am, not Today.

    function dayStart(d) {
        return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime() / 1000;
    }

    // Explorer's groups for "Date modified", in its order and with its
    // words. Weeks start on the locale's first day, as Explorer's do (Sunday
    // in the US, Monday in most of Europe). A date in the future, from a
    // clock that was wrong or a file from another time zone, is Today.
    function dateGroup(mtime) {
        if (!mtime) return "Unknown";
        const now = new Date();
        const today = root.dayStart(now);
        const t = mtime;
        if (t >= today) return "Today";
        if (t >= today - 86400) return "Yesterday";
        const first = Qt.locale().firstDayOfWeek;          // 0 = Sunday … 6
        const sinceStart = (now.getDay() - first + 7) % 7;  // days into this week
        const weekStart = today - sinceStart * 86400;
        if (t >= weekStart) return "Earlier this week";
        if (t >= weekStart - 7 * 86400) return "Last week";
        const monthStart = new Date(now.getFullYear(), now.getMonth(), 1).getTime() / 1000;
        if (t >= monthStart) return "Earlier this month";
        const lastMonthStart = new Date(now.getFullYear(), now.getMonth() - 1, 1).getTime() / 1000;
        if (t >= lastMonthStart) return "Last month";
        const yearStart = new Date(now.getFullYear(), 0, 1).getTime() / 1000;
        if (t >= yearStart) return "Earlier this year";
        return "A long time ago";
    }

    // ── names and paths ───────────────────────────────────────────────────
    function join(dir, name) {
        if (dir === "/") return "/" + name;
        return dir.replace(/\/+$/, "") + "/" + name;
    }

    function parent(path) {
        if (!path || path === "/") return "/";
        const cut = path.replace(/\/+$/, "").lastIndexOf("/");
        return cut <= 0 ? "/" : path.slice(0, cut);
    }

    function basename(path) {
        if (!path || path === "/") return "/";
        const parts = path.replace(/\/+$/, "").split("/");
        return parts[parts.length - 1] || "/";
    }

    // "~/.config/quickshell" rather than the full path, for the breadcrumb.
    function pretty(path) {
        if (path === root.home) return "~";
        if (path.indexOf(root.home + "/") === 0) return "~" + path.slice(root.home.length);
        return path;
    }

    // The breadcrumb's segments: [{ label, path }], root first.
    function crumbs(path) {
        const out = [];
        if (path.indexOf(root.home) === 0) {
            out.push({ label: "~", path: root.home });
            const rest = path.slice(root.home.length).replace(/^\/+/, "");
            let at = root.home;
            if (rest) for (const part of rest.split("/")) {
                at = root.join(at, part);
                out.push({ label: part, path: at });
            }
        } else {
            out.push({ label: "/", path: "/" });
            let at = "";
            for (const part of path.split("/")) {
                if (!part) continue;
                at = at + "/" + part;
                out.push({ label: part, path: at });
            }
        }
        return out;
    }

    // ── sizes and times ───────────────────────────────────────────────────
    function humanSize(bytes) {
        if (bytes < 1000) return bytes + " B";
        const units = ["KB", "MB", "GB", "TB"];
        let v = bytes / 1000, i = 0;
        while (v >= 1000 && i < units.length - 1) { v /= 1000; i++; }
        return (v < 10 ? v.toFixed(1) : Math.round(v)) + " " + units[i];
    }

    function humanTime(epoch) {
        if (!epoch) return "";
        const d = new Date(epoch * 1000);
        const now = new Date();
        const sameDay = d.toDateString() === now.toDateString();
        if (sameDay) return Qt.formatTime(d, "HH:mm");
        if (d.getFullYear() === now.getFullYear()) return Qt.formatDate(d, "d MMM");
        return Qt.formatDate(d, "d MMM yyyy");
    }

    // ── the icon for an entry ─────────────────────────────────────────────
    // From the extension, not from a MIME lookup. Asking gio for the content
    // type of every file would be a second process over the whole directory
    // for something only the glyph depends on, and the design's icons are a
    // handful of shapes rather than a full MIME set.
    readonly property var extIcons: ({
        // text and code
        txt: "stickyNote", md: "stickyNote", rst: "stickyNote", log: "stickyNote",
        qml: "code", js: "code", ts: "code", py: "code", sh: "code", bash: "code",
        zsh: "code", fish: "code", lua: "code", c: "code", h: "code", cpp: "code",
        rs: "code", go: "code", java: "code", rb: "code", php: "code",
        json: "code", yaml: "code", yml: "code", toml: "code", xml: "code",
        ini: "code", conf: "code", css: "code", html: "code", nix: "code",
        // pictures
        png: "image", jpg: "image", jpeg: "image", gif: "image", webp: "image",
        svg: "image", bmp: "image", ico: "image", avif: "image", tiff: "image",
        // sound and moving pictures
        mp3: "music", flac: "music", ogg: "music", wav: "music", m4a: "music",
        opus: "music", aac: "music",
        mp4: "film", mkv: "film", webm: "film", mov: "film", avi: "film",
        // a bag of files, and a thing you install — not the same glyph,
        // because "can I open this" and "can I run this" are not the same
        // question
        zip: "archive", tar: "archive", gz: "archive", xz: "archive",
        zst: "archive", bz2: "archive", "7z": "archive", rar: "archive",
        tgz: "archive", txz: "archive", tbz: "archive", lz4: "archive",
        bundle: "archive", pack: "archive", cbz: "archive", jar: "archive",
        pkg: "package", deb: "package", rpm: "package", appimage: "package",
        apk: "package", flatpak: "package", snap: "package", msi: "package",
        exe: "package", xbps: "package", "pkg.tar.zst": "package",
        // documents, which used to come back as the generic page — a
        // Downloads folder is mostly these, so mostly it told you nothing
        pdf: "pdf", ps: "pdf", eps: "pdf",
        doc: "doc", docx: "doc", odt: "doc", rtf: "doc", tex: "doc",
        csv: "sheet", tsv: "sheet", xls: "sheet", xlsx: "sheet", ods: "sheet",
        ppt: "slides", pptx: "slides", odp: "slides",
        epub: "book", mobi: "book", azw: "book", azw3: "book", djvu: "book",
        // music, as written rather than recorded
        mid: "music", midi: "music", mscz: "music", mscx: "music",
        musicxml: "music", mxl: "music", abc: "music",
        // disc and disk images
        iso: "disk", img: "disk", qcow2: "disk", vdi: "disk", vmdk: "disk",
        dmg: "disk", squashfs: "disk",
        // data you query rather than read
        db: "database", sqlite: "database", sqlite3: "database", mdb: "database",
        // secrets and the things that vouch for them
        pem: "key", key: "key", crt: "key", cer: "key", pub: "key",
        gpg: "key", asc: "key", sig: "key", kbx: "key", p12: "key",
        // checksum lists
        sha256: "hash", sha512: "hash", sha1: "hash", md5: "hash",
        sum: "hash", sums: "hash", checksum: "hash",
        // the rest
        desktop: "panelsTopLeft",
        ttf: "font", otf: "font", woff: "font", woff2: "font", ttc: "font",
        torrent: "download"
    })

    // Files with no extension worth reading, matched on the whole name.
    // `SHA256SUMS` and `Makefile` are not rare and both used to come back
    // as the generic page.
    readonly property var nameIcons: ({
        makefile: "code", dockerfile: "code", "cmakelists.txt": "code",
        pkgbuild: "code", justfile: "code", rakefile: "code", "gnumakefile": "code",
        vagrantfile: "code", procfile: "code", brewfile: "code",
        license: "doc", licence: "doc", copying: "doc", notice: "doc",
        authors: "doc", contributors: "doc", changelog: "doc", news: "doc",
        readme: "stickyNote", todo: "stickyNote", install: "stickyNote",
        ".gitignore": "code", ".gitattributes": "code", ".editorconfig": "code",
        ".gitmodules": "code", ".dockerignore": "code", ".npmrc": "code",
        ".bashrc": "code", ".zshrc": "code", ".profile": "code",
        ".bash_profile": "code", ".inputrc": "code", ".vimrc": "code"
    })

    readonly property var nameNames: ({
        makefile: "Makefile", dockerfile: "Dockerfile",
        "cmakelists.txt": "CMake script", pkgbuild: "Build script",
        justfile: "Justfile", rakefile: "Rakefile", gnumakefile: "Makefile",
        vagrantfile: "Vagrantfile", procfile: "Procfile", brewfile: "Brewfile",
        license: "Licence", licence: "Licence", copying: "Licence",
        notice: "Notice", authors: "Credits", contributors: "Credits",
        changelog: "Changelog", news: "Changelog",
        readme: "Readme", todo: "Notes", install: "Instructions",
        ".gitignore": "Git config", ".gitattributes": "Git config",
        ".gitmodules": "Git config", ".editorconfig": "Configuration",
        ".dockerignore": "Configuration", ".npmrc": "Configuration",
        ".bashrc": "Shell config", ".zshrc": "Shell config",
        ".profile": "Shell config", ".bash_profile": "Shell config",
        ".inputrc": "Configuration", ".vimrc": "Configuration"
    })

    // A checksum list is named for its algorithm rather than suffixed with
    // it: SHA256SUMS, sha512sum.txt, MD5SUM. One pattern catches the lot.
    readonly property var checksumRe: /^(md5|sha\d*)(sums?|sum)?(\.txt)?$/i

    function iconFor(entry) {
        if (!entry) return "file";
        if (entry.dir) return "folder";
        if (entry.broken) return "x";

        const lower = entry.name.toLowerCase();
        if (root.nameIcons[lower]) return root.nameIcons[lower];
        if (root.checksumRe.test(entry.name)) return "hash";

        // A two-part suffix first, so .tar.gz is an archive rather than
        // whatever .gz alone would say, and .pkg.tar.zst is a package.
        const parts = lower.split(".");
        if (parts.length > 2) {
            const two = parts.slice(-2).join(".");
            if (root.extIcons[two]) return root.extIcons[two];
            if (parts.length > 3) {
                const three = parts.slice(-3).join(".");
                if (root.extIcons[three]) return root.extIcons[three];
            }
        }
        const dot = entry.name.lastIndexOf(".");
        if (dot > 0) {
            const ext = lower.slice(dot + 1);
            if (root.extIcons[ext]) return root.extIcons[ext];
        }

        // Nothing in the name said what it is, but the mode might: a file
        // you can run is a program, and a whole row of downloaded binaries
        // showing the same blank page was the complaint that started this.
        if (entry.exec) return "terminal";
        return "file";
    }

    // The paths inside a drop. Qt hands back `urls` when the source set
    // them, and otherwise the raw text/uri-list, which also carries comment
    // lines beginning with '#' per the spec.
    function pathsFromDrop(drop) {
        const out = [];
        const add = u => {
            const s = String(u || "").trim();
            if (!s || s.charAt(0) === "#") return;
            if (s.indexOf("file://") !== 0) return;
            let p = s.slice("file://".length);
            try { p = decodeURIComponent(p); } catch (e) {}
            if (p && out.indexOf(p) < 0) out.push(p);
        };
        if (drop.urls && drop.urls.length) for (const u of drop.urls) add(u);
        else if (drop.text) for (const line of String(drop.text).split(/\r?\n/)) add(line);
        return out;
    }

    // A path as a URL Qt will open. Each segment is encoded separately so
    // the separators survive: a name containing '#' would otherwise be read
    // as a fragment and everything after it dropped, and one containing '%'
    // would be read as an escape.
    function fileUrl(path) {
        const parts = String(path).split("/").map(encodeURIComponent);
        return "file://" + parts.join("/");
    }

    // What a file is, in words, for the list view's Type column and the
    // properties panel. From the extension, like the glyph: asking the
    // system for a MIME type per file is a process per file.
    readonly property var extNames: ({
        txt: "Text", md: "Markdown", rst: "Text", log: "Log",
        qml: "QML", js: "JavaScript", ts: "TypeScript", py: "Python",
        sh: "Shell script", bash: "Shell script", zsh: "Shell script",
        fish: "Shell script", lua: "Lua", c: "C source", h: "C header",
        cpp: "C++ source", rs: "Rust", go: "Go", java: "Java", rb: "Ruby",
        php: "PHP", json: "JSON", yaml: "YAML", yml: "YAML", toml: "TOML",
        xml: "XML", ini: "Configuration", conf: "Configuration",
        css: "Stylesheet", html: "HTML", nix: "Nix",
        png: "PNG image", jpg: "JPEG image", jpeg: "JPEG image",
        gif: "GIF image", webp: "WebP image", svg: "SVG image",
        bmp: "Bitmap image", ico: "Icon", avif: "AVIF image", tiff: "TIFF image",
        mp3: "MP3 audio", flac: "FLAC audio", ogg: "Ogg audio", wav: "WAV audio",
        m4a: "AAC audio", opus: "Opus audio", aac: "AAC audio",
        mp4: "MP4 video", mkv: "Matroska video", webm: "WebM video",
        mov: "QuickTime video", avi: "AVI video",
        zip: "ZIP archive", tar: "Tar archive", gz: "Gzip archive",
        xz: "XZ archive", zst: "Zstd archive", bz2: "Bzip2 archive",
        "7z": "7-Zip archive", rar: "RAR archive", tgz: "Tar archive",
        txz: "Tar archive", tbz: "Tar archive", lz4: "LZ4 archive",
        "tar.gz": "Tar archive", "tar.xz": "Tar archive",
        "tar.bz2": "Tar archive", "tar.zst": "Tar archive",
        bundle: "Git bundle", pack: "Git pack", cbz: "Comic book",
        jar: "Java archive",
        pkg: "Package", deb: "Debian package", rpm: "RPM package",
        appimage: "AppImage", apk: "Android package", flatpak: "Flatpak",
        snap: "Snap package", msi: "Installer", exe: "Windows program",
        xbps: "XBPS package", "pkg.tar.zst": "Arch package",
        pdf: "PDF document", ps: "PostScript", eps: "EPS image",
        doc: "Word document", docx: "Word document", odt: "Text document",
        rtf: "Rich text", tex: "LaTeX",
        csv: "CSV data", tsv: "TSV data",
        xls: "Excel workbook", xlsx: "Excel workbook", ods: "Spreadsheet",
        ppt: "Presentation", pptx: "Presentation", odp: "Presentation",
        epub: "EPUB book", mobi: "Kindle book", azw: "Kindle book",
        azw3: "Kindle book", djvu: "DjVu document",
        mid: "MIDI", midi: "MIDI", mscz: "MuseScore score",
        mscx: "MuseScore score", musicxml: "MusicXML score", mxl: "MusicXML score",
        abc: "ABC notation",
        iso: "Disc image", img: "Disk image", qcow2: "Disk image",
        vdi: "Disk image", vmdk: "Disk image", dmg: "Disk image",
        squashfs: "SquashFS image",
        db: "Database", sqlite: "SQLite database", sqlite3: "SQLite database",
        mdb: "Database",
        pem: "Certificate", key: "Private key", crt: "Certificate",
        cer: "Certificate", pub: "Public key", gpg: "OpenPGP data",
        asc: "OpenPGP data", sig: "Signature", kbx: "Keyring",
        p12: "Key bundle",
        sha256: "Checksum", sha512: "Checksum", sha1: "Checksum",
        md5: "Checksum", sum: "Checksum", sums: "Checksum",
        checksum: "Checksum",
        desktop: "Shortcut",
        ttf: "Font", otf: "Font", woff: "Web font", woff2: "Web font",
        ttc: "Font collection",
        torrent: "Torrent"
    })

    // The words beside the glyph, and they follow the same route through
    // the name so the two cannot disagree — a row saying "Package" under
    // an archive crate would be worse than either alone.
    function typeLabel(entry) {
        if (!entry) return "";
        if (entry.dir) return "Folder";
        if (entry.broken) return "Broken link";
        const suffix = entry.link ? " (link)" : "";

        const lower = entry.name.toLowerCase();
        if (root.checksumRe.test(entry.name)) return "Checksum" + suffix;
        if (root.nameNames[lower]) return root.nameNames[lower] + suffix;

        const parts = lower.split(".");
        if (parts.length > 2) {
            const two = parts.slice(-2).join(".");
            if (root.extNames[two]) return root.extNames[two] + suffix;
            if (parts.length > 3) {
                const three = parts.slice(-3).join(".");
                if (root.extNames[three]) return root.extNames[three] + suffix;
            }
        }
        const dot = entry.name.lastIndexOf(".");
        if (dot > 0) {
            const ext = lower.slice(dot + 1);
            if (root.extNames[ext]) return root.extNames[ext] + suffix;
            // An unknown suffix is still worth printing, but only when it
            // looks like one: "Show must goon 9_20" has a dot in it and no
            // extension, and "9_20 FILE" is a lie about the file.
            if (/^[a-z0-9]{1,8}$/.test(ext)) return ext.toUpperCase() + " file" + suffix;
        }
        if (entry.exec) return "Program" + suffix;
        return entry.link ? "Link" : "File";
    }

    // Images are shown as themselves. Anything else would need the
    // freedesktop thumbnailers, which is a separate piece of work.
    readonly property var previewExts: ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"]

    function canPreview(entry) {
        if (!entry || entry.dir) return false;
        const dot = entry.name.lastIndexOf(".");
        if (dot <= 0) return false;
        return root.previewExts.indexOf(entry.name.slice(dot + 1).toLowerCase()) >= 0;
    }

    // ── places ────────────────────────────────────────────────────────────
    // The XDG user directories, as the sidebar shows them. Read from
    // user-dirs.dirs rather than assumed, because they are translated and
    // relocatable — a German session has ~/Bilder, not ~/Pictures.
    property var places: []


    function buildPlaces() {
        const text = Sys.readFile(root.home + "/.config/user-dirs.dirs") || "";
        const dirs = {};
        for (const line of text.split("\n")) {
            const m = /^\s*XDG_([A-Z_]+)_DIR\s*=\s*"(.*)"\s*$/.exec(line);
            if (!m) continue;
            dirs[m[1]] = m[2].replace(/^\$HOME/, root.home);
        }
        const want = [
            { key: "DESKTOP", label: "Desktop", icon: "monitor" },
            { key: "DOCUMENTS", label: "Documents", icon: "stickyNote" },
            { key: "DOWNLOAD", label: "Downloads", icon: "download" },
            { key: "PICTURES", label: "Pictures", icon: "image" },
            { key: "MUSIC", label: "Music", icon: "music" },
            { key: "VIDEOS", label: "Videos", icon: "film" }
        ];
        root.downloadsDir = dirs.DOWNLOAD && dirs.DOWNLOAD !== root.home ? dirs.DOWNLOAD : root.home + "/Downloads";
        const out = [{ label: "Home", path: root.home, icon: "home" }];
        for (const w of want) {
            const p = dirs[w.key];
            // A directory that is just $HOME means "not configured", and one
            // that does not exist should not be offered.
            if (!p || p === root.home) continue;
            out.push({ label: w.label, path: p, icon: w.icon });
        }
        out.push({ label: "Trash", path: root.trashFiles, icon: "trash", trash: true });
        root.places = out;
        root.refreshCounts();
    }

    Component.onCompleted: { loadPrefs(); buildPlaces(); }

    // The item counts beside each place. One process for all of them, and
    // only counted once per open — a count that updates per keystroke would
    // mean walking every one of those directories on every change.
    property var placeCounts: ({})

    property Proc countProc: Proc {
        onFinished: (code, out, err) => {
            const counts = {};
            const lines = out.trim().split("\n");
            const paths = countProc.forPaths || [];
            for (let i = 0; i < paths.length && i < lines.length; i++)
                counts[paths[i]] = parseInt(lines[i], 10) || 0;
            root.placeCounts = counts;
        }
        // Which paths this run asked about, so the numbers can be matched
        // back to them by position rather than re-derived from `places`,
        // which may have changed by the time the answer arrives.
        property var forPaths: []
    }

    function refreshCounts() {
        const paths = (places || []).map(p => p.path).concat(root.bookmarks);
        if (!paths.length) return;
        countProc.forPaths = paths;
        countProc.command = ["sh", "-c",
            // One dot per entry, counted as characters. `wc -l` would
            // count a newline *inside* a filename as another file — a
            // directory holding "we\\nird.txt" reported one item too many.
            'for d in "$@"; do '
            + 'n=$(find "$d" -mindepth 1 -maxdepth 1 -printf . 2>/dev/null | wc -c); '
            + 'printf "%s\\n" "$n"; done',
            "count"].concat(paths);
        countProc.running = true;
    }

    // ── bookmarks ─────────────────────────────────────────────────────────
    // The sidebar's PINNED section: folders you put there yourself. Kept as a newline-separated list in theme.json, because a
    // path can contain anything except a newline and a NUL, so there is no
    // separator to escape.
    readonly property var bookmarks: {
        const raw = root.bookmarksRaw || "";
        const out = [];
        for (const line of raw.split("\n")) {
            const p = line.trim();
            if (p && out.indexOf(p) < 0) out.push(p);
        }
        return out;
    }

    function isBookmarked(path) { return root.bookmarks.indexOf(path) >= 0; }

    function toggleBookmark(path) {
        if (!path) return;
        const out = root.bookmarks.slice();
        const at = out.indexOf(path);
        if (at >= 0) out.splice(at, 1); else out.push(path);
        root.bookmarksRaw = out.join("\n");
        root.refreshCounts();
    }

    // ── the trash ─────────────────────────────────────────────────────────
    // Read straight from the freedesktop layout rather than through
    // `trash://`. `gio trash <file>` writes that layout with no help, but
    // `gio trash --list` and `--empty` go through the gvfs daemon and fail
    // with "Operation not supported" when it is not running — which on a
    // Hyprland session it often is not. The spec is two directories, so
    // this reads them.
    readonly property string trashDir:
        Sys.env("XDG_DATA_HOME") !== "" ? Sys.env("XDG_DATA_HOME") + "/Trash"
                                        : root.home + "/.local/share/Trash"
    readonly property string trashFiles: trashDir + "/files"
    readonly property string trashInfo: trashDir + "/info"

    function isTrash(path) { return path === root.trashFiles; }

    // Where a trashed file came from, so it can go back. The .trashinfo is
    // a small ini beside it; Path is URL-encoded per the spec.
    property var trashOrigins: ({})

    property Proc trashInfoProc: Proc {
        onFinished: (code, out, err) => {
            {
                const map = {};
                // One record per file: name, then its original path.
                for (const rec of out.split("\0")) {
                    if (!rec) continue;
                    const cut = rec.indexOf("\n");
                    if (cut < 0) continue;
                    const name = rec.slice(0, cut);
                    const orig = rec.slice(cut + 1).trim();
                    if (!name || !orig) continue;
                    try { map[name] = decodeURIComponent(orig); }
                    catch (e) { map[name] = orig; }
                }
                root.trashOrigins = map;
            }
        }
    }

    function readTrashInfo() {
        trashInfoProc.command = ["sh", "-c",
            'cd "$1" 2>/dev/null || exit 0; '
            + 'for f in *.trashinfo; do '
            + '  [ -e "$f" ] || continue; '
            + '  n=${f%.trashinfo}; '
            + '  p=$(sed -n "s/^Path=//p" "$f" | head -n1); '
            + '  printf "%s\\n%s\\0" "$n" "$p"; done',
            "trashinfo", root.trashInfo];
        trashInfoProc.running = true;
    }

    // Put one back where it came from. gio move rather than mv, so a file
    // that was trashed from another filesystem still lands correctly.
    function restoreFromTrash(name) {
        const from = root.join(root.trashFiles, name);
        const to = root.trashOrigins[name];
        if (!to) {
            root.lastError = "No record of where that came from";
            root.failed(root.lastError);
            return;
        }
        // The .trashinfo has to go with it, or the trash keeps a record of a
        // file that is no longer there.
        root.lastError = "";
        root.pendingDir = root.trashFiles;
        action.command = ["sh", "-c",
            'gio move -- "$1" "$2" && rm -f -- "$3"',
            "restore", from, to, root.join(root.trashInfo, name + ".trashinfo")];
        action.running = true;
    }

    // Emptying is the one irreversible thing in here, so nothing calls it
    // without asking first — see the window's confirmation bar.
    function emptyTrash() {
        root.lastError = "";
        root.pendingDir = root.trashFiles;
        action.command = ["sh", "-c",
            'rm -rf -- "$1"/* "$1"/.[!.]* "$2"/* "$2"/.[!.]* 2>/dev/null; exit 0',
            "empty", root.trashFiles, root.trashInfo];
        action.running = true;
    }

    // ── what a thing is ───────────────────────────────────────────────────
    // Everything the properties panel shows that the listing does not
    // already know: permissions, owner, link target, and for a folder the
    // size of what is inside it.
    //
    // A folder's size is `du`, which is a walk of the whole tree, so it is
    // only ever done for the one thing you asked about.
    property var details: ({})
    property bool inspecting: false

    property Proc inspectProc: Proc {
        onFinished: (code, out, err) => {
            root.inspecting = false;
            const f = out.split("\u0000");
            if (f.length < 6) return;
            root.details = {
                path: f[0],
                perms: f[1],
                owner: f[2] + ":" + f[3],
                bytes: parseInt(f[4], 10) || 0,
                target: f[5].trim(),
                items: parseInt(f[6], 10) || 0
            };
        }
    }

    function inspect(path, isDir) {
        root.details = ({});
        root.inspecting = true;
        // NUL between the fields, because every one of them can contain
        // whitespace and the last is a path.
        inspectProc.command = ["sh", "-c",
            'p="$1"; '
            + 'printf "%s\\0" "$p" '
            + '"$(stat -c %A -- "$p" 2>/dev/null)" '
            + '"$(stat -c %U -- "$p" 2>/dev/null)" '
            + '"$(stat -c %G -- "$p" 2>/dev/null)" '
            + '"$(if [ -d "$p" ]; then du -sb -- "$p" 2>/dev/null | cut -f1; '
            + '   else stat -c %s -- "$p" 2>/dev/null; fi)" '
            + '"$(readlink -- "$p" 2>/dev/null)" '
            + '"$(if [ -d "$p" ]; then find "$p" -mindepth 1 -printf . 2>/dev/null | wc -c; '
            + '   else echo 0; fi)"',
            "inspect", path];
        inspectProc.running = true;
    }

    // ── free space ────────────────────────────────────────────────────────
    // Where the folder you're in is: what's free, of how much.
    property string freeSpace: ""
    property real usedFraction: -1

    property Proc dfProc: Proc {
        onFinished: (code, out, err) => {
            // `df -B1 --output=size,used,avail`: a header, then three numbers.
            const lines = out.trim().split("\n");
            const f = (lines[lines.length - 1] || "").trim().split(/\s+/).map(x => parseInt(x, 10));
            if (f.length < 3 || f.some(isNaN) || f[0] <= 0) { root.freeSpace = ""; root.usedFraction = -1; return; }
            root.freeSpace = root.humanSize(f[2]) + " free of " + root.humanSize(f[0]);
            root.usedFraction = Math.max(0, Math.min(1, (f[0] - f[2]) / f[0]));
        }
    }

    function checkFree(path) {
        dfProc.command = ["df", "-B1", "--output=size,used,avail", path];
        dfProc.running = true;
        root.readDrives();
    }

    // ── drives ────────────────────────────────────────────────────────────
    // The sidebar's Drives: each disk once — a btrfs disk is mounted as /,
    // /home and more, all one device — with what's used of it. The system
    // disk, any other partition you have mounted, and USB drives while they
    // are in. [{ label, path, icon, size, used, avail, removable }]
    property var drives: []
    property Proc drivesProc: Proc {
        onFinished: (code, out, err) => {
            const seen = {};
            const list = [];
            for (const line of out.trim().split("\n").slice(1)) {
                const f = line.trim().split(/\s+/);
                if (f.length < 6) continue;
                const [src, type] = f;
                const size = parseInt(f[2], 10), used = parseInt(f[3], 10), avail = parseInt(f[4], 10);
                const target = f.slice(5).join(" ");
                if (!src.startsWith("/dev/") || isNaN(size) || size <= 0) continue;
                // Not the boot partition, nor the system's own corners.
                if (/^\/(boot|efi)(\/|$)/.test(target) || /^\/(var|snap|run\/(?!media))(\/|$)/.test(target)) continue;
                const dev = src.replace(/\[.*\]$/, "");
                const removable = /^\/run\/media\/|^\/media\//.test(target);
                const label = target === "/" ? "System"
                            : target === root.home ? "Home"
                            : target.split("/").filter(x => x).pop() || target;
                const d = { label: label, path: target, icon: "disk", size: size, used: used, avail: avail,
                            removable: removable };
                // One per device: the shortest mount point stands for it.
                if (seen[dev] !== undefined) {
                    if (target.length < list[seen[dev]].path.length) list[seen[dev]] = d;
                    continue;
                }
                seen[dev] = list.length;
                list.push(d);
            }
            list.sort((a, b) => (a.path === "/" ? -1 : b.path === "/" ? 1 : 0) || (a.removable - b.removable) || a.label.localeCompare(b.label));
            root.drives = list;
        }
    }
    function readDrives() {
        if (drivesProc.running) return;
        drivesProc.command = ["df", "-B1", "--output=source,fstype,size,used,avail,target",
                              "-x", "tmpfs", "-x", "devtmpfs", "-x", "efivarfs", "-x", "squashfs", "-x", "overlay"];
        drivesProc.running = true;
    }

    // ── acting on files ───────────────────────────────────────────────────
    // Everything below goes through gio, and every path is its own argv
    // entry. Nothing is interpolated into a shell string, so a file named
    // `; rm -rf ~` is only ever a name.
    signal changed(string path)
    signal failed(string message)

    property string pendingDir: ""

    property Proc action: Proc {
        onFinished: (code, out, err) => {
            const t = String(err || "").trim();
            if (code === 0) {
                root.lastError = "";
            } else {
                // Whatever the tool said, minus its own name at the front.
                root.lastError = t ? t.split("\n")[0].replace(/^(gio|cp|mv|rm):\s*/, "")
                                   : "That didn't work";
                root.failed(root.lastError);
            }
            root.changed(root.pendingDir);
            root.refreshCounts();
        }
    }

    function run(argv, dir) {
        root.lastError = "";
        root.pendingDir = dir || "";
        action.command = argv;
        action.running = true;
    }

    // Deleting means the trash, always. There is no confirmation because
    // there is nothing to confirm: it is reversible, from here or from any
    // other file manager.
    function trash(paths, dir) {
        if (!paths || !paths.length) return;
        run(["gio", "trash"].concat(paths), dir);
    }

    // Hiding and showing things again, by name, in the folder's `.hidden`.
    // Names are arguments, never part of the script.
    function hide(dir, names) {
        if (!dir || !names || !names.length) return;
        run(["sh", "-c",
             'f="$1/.hidden"; shift; touch -- "$f" || exit 1; '
             + 'for n; do grep -qxF -- "$n" "$f" || printf "%s\\n" "$n" >> "$f"; done',
             "hide", dir].concat(names), dir);
    }
    function unhide(dir, names) {
        if (!dir || !names || !names.length) return;
        run(["sh", "-c",
             'f="$1/.hidden"; shift; [ -f "$f" ] || exit 0; '
             + 'tmp=$(mktemp "$f.XXXXXX") || exit 1; cp -- "$f" "$tmp"; '
             + 'for n; do grep -vxF -- "$n" "$tmp" > "$tmp.n"; mv -- "$tmp.n" "$tmp"; done; '
             // Nothing left hidden: no empty .hidden lying about.
             + 'if [ -s "$tmp" ]; then mv -- "$tmp" "$f"; else rm -f -- "$tmp" "$f"; fi',
             "unhide", dir].concat(names), dir);
    }

    function makeDirectory(path) {
        run(["gio", "mkdir", path], root.parent(path));
    }

    function rename(path, name) {
        if (!name || name.indexOf("/") >= 0) {
            root.lastError = "A name cannot contain '/'";
            root.failed(root.lastError);
            return;
        }
        run(["gio", "rename", path, name], root.parent(path));
    }

    // Copy and move are cp and mv, not `gio copy` and `gio move`, for two
    // measured reasons:
    //
    //   `gio copy` refuses a directory outright — "Can't recursively copy
    //   directory", exit 1 — so pasting a folder simply did not work. There
    //   is no recursive flag; the option that looks like one, -p, is
    //   --progress. (--preserve is the attribute one, and has no short form,
    //   which is how -p came to be in here claiming to preserve anything.)
    //
    //   Neither gio verb has a conflict policy that suits a shell: the
    //   default overwrites silently, and -i prompts on a terminal that does
    //   not exist, so it would hang. --backup=numbered keeps whatever was
    //   there as name.~1~ and needs nobody to answer a question.
    //
    // cp -a is recursive and does preserve mode, ownership and timestamps;
    // mv handles a cross-device move by copying, the same as gio move. The
    // listing is local-only anyway, since it is `find`.
    function copy(paths, dir) {
        if (!paths || !paths.length) return;
        run(["cp", "-a", "--backup=numbered", "--"].concat(paths).concat([dir]), dir);
    }

    function move(paths, dir) {
        if (!paths || !paths.length) return;
        run(["mv", "--backup=numbered", "--"].concat(paths).concat([dir]), dir);
    }

    // The system clipboard, for "copy path". wl-copy reads the text from
    // stdin rather than argv, so a path containing anything at all — a
    // newline included — survives the trip.
    property Proc clipProc: Proc {}

    function copyPathToClipboard(paths) {
        if (!paths || !paths.length) return;
        clipProc.command = ["sh", "-c",
            'printf %s "$1" | wl-copy 2>/dev/null || printf %s "$1" | xclip -selection clipboard 2>/dev/null',
            "copy-path", paths.join("\n")];
        clipProc.running = true;
    }

    // Deleting outright. The one irreversible thing in here besides
    // emptying the trash, and the window asks before calling it.
    function deletePermanently(paths, dir) {
        if (!paths || !paths.length) return;
        run(["rm", "-rf", "--"].concat(paths), dir);
    }

    // A copy beside the original. cp's own --backup names the *existing*
    // file, which is the wrong way round here, so the name is worked out
    // first: "a report.pdf" becomes "a report (copy).pdf", then
    // "a report (copy 2).pdf". The loop stops at 99 rather than spinning.
    function duplicate(paths, dir) {
        if (!paths || !paths.length) return;
        run(["sh", "-c",
            'for p in "$@"; do '
            + '  b=${p##*/}; d=${p%/*}; '
            + '  case "$b" in *.*) stem=${b%.*}; ext=.${b##*.};; *) stem=$b; ext=;; esac; '
            + '  n=1; '
            + '  while [ -e "$d/$stem (copy$( [ $n -gt 1 ] && echo " $n" ))$ext" ]; do '
            + '    n=$((n+1)); [ $n -gt 99 ] && exit 1; done; '
            + '  cp -a -- "$p" "$d/$stem (copy$( [ $n -gt 1 ] && echo " $n" ))$ext" || exit 1; '
            + 'done',
            "duplicate"].concat(paths), dir);
    }

    // An empty file, the way Explorer's New > Text Document works.
    // `body` is what it starts with (a script's shebang, a page's skeleton);
    // `exec` makes it runnable. Never overwrites: an existing name fails.
    function newFile(path, body, exec) {
        run(["sh", "-c", '[ -e "$1" ] && exit 1; printf "%s" "$2" > "$1" || exit 1; [ "$3" = 1 ] && chmod +x -- "$1"; exit 0',
             "new-file", path, body || "", exec ? "1" : "0"],
            root.parent(path));
    }

    function cut(paths) { root.clipboard = { paths: (paths || []).slice(), cut: true }; }
    function copyToClipboard(paths) { root.clipboard = { paths: (paths || []).slice(), cut: false }; }

    function paste(dir) {
        const c = root.clipboard;
        if (!c || !(c.paths || []).length) return;
        if (c.cut) { move(c.paths, dir); root.clipboard = { paths: [], cut: false }; }
        else copy(c.paths, dir);
    }

    // Opening is the desktop's decision, not ours: `gio open` follows the
    // same default-application table every other application uses.
    // `gio open` consults the same default-application table every GTK app
    // uses, but it is the glib one: on a session with no portal running, or
    // with a mimeapps.list that only xdg-utils understands, it can come back
    // having done nothing at all. xdg-open is the wider net — it falls
    // through desktop-specific openers to its own generic handling — so try
    // gio first and hand off to xdg-open when it fails.
    //
    // This is one `sh -c` rather than two spawns because the fallback has to
    // depend on the first one's exit status. The path is still $1, not
    // interpolated, so a filename remains only a filename.
    function open(path) {
        Sys.execDetached(["sh", "-c",
            'gio open -- "$1" 2>/dev/null || xdg-open "$1" 2>/dev/null || '
            + 'handlr open "$1" 2>/dev/null || mimeopen -n "$1" 2>/dev/null',
            "open-file", path]);
    }

    // Open with a chooser, for when the default is not what you want.
    // Nothing here ships a picker of its own; these are the ones desktops
    // actually provide, tried in turn.
    function openWith(path) {
        Sys.execDetached(["sh", "-c",
            'mimeopen -a "$1" 2>/dev/null || handlr launch "$1" 2>/dev/null || '
            + 'exo-open "$1" 2>/dev/null || gio open -- "$1"',
            "open-with", path]);
    }

    function openTerminal(dir) {
        // No dock table to ask in a standalone app, so which terminal to
        // open is worked out here.
        //
        // A name in settings.json wins, because someone who set one meant
        // it. Otherwise: the shell's own terminal, then $TERMINAL — which
        // the session sets and which is the answer every other program
        // uses — then the usual suspects, so this still opens something
        // on a machine that has none of ours.
        //
        // `cd` first rather than passing --working-directory, because not
        // every terminal in that list spells it the same way, and a shell
        // started in the right directory needs no flag at all.
        const chosen = root.terminal.trim();
        const script =
            'cd "$1" || exit 1; '
            + (chosen !== "" ? 'exec ' + chosen + '; ' : '')
            + 'command -v hyprshell-term >/dev/null 2>&1 && exec hyprshell-term; '
            + 'for d in "$HOME/.local/bin" /usr/local/bin /usr/bin; do '
            + '[ -x "$d/hyprshell-term" ] && exec "$d/hyprshell-term"; done; '
            + '[ -n "${TERMINAL:-}" ] && command -v "$TERMINAL" >/dev/null 2>&1 '
            + '&& exec "$TERMINAL"; '
            + 'for t in kitty foot alacritty wezterm konsole gnome-terminal xterm; do '
            + 'command -v "$t" >/dev/null 2>&1 && exec "$t"; done';
        Sys.execDetached(["sh", "-c", script, "open-term", dir]);
    }
}
