# WebKit on Windows: experiment

Goal: find out whether WebKit's own Windows port is good enough to build this browser on.
Nothing here has been run on Windows yet.

## Before you start
- At least 100 GB free on the Windows drive (a rough figure; the docs give none).
- Plug in the charger and stop the laptop from sleeping. Expect hours for the first build.
- Close other apps while it builds.

## Stage 1: build it
1. Right-click `setup.cmd`, "Run as administrator".
2. Install Visual Studio with "Desktop development with C++" and turn on Developer Mode.
3. Open a new window and run `build.cmd`.
4. Run `C:\W\WebKit\WebKitBuild\Release\bin64\MiniBrowser.exe`.

If it fails, copy the end of `C:\W\build.log`. If memory ran out, run `set JOBS=4` and then
`build.cmd` in the same Command Prompt.

## Stage 2: find the gaps
Do not sign in with real accounts: this is an unreleased test browser, and its sandboxing
has not been checked.

| Check | Try | Result |
|---|---|---|
| Everyday pages | a news site, Wikipedia, GitHub | |
| Web apps | a mail or docs demo, a map | |
| Video | YouTube at 1080p, fullscreen, seeking | |
| Audio | any music or podcast page | |
| WebGL | get.webgl.org | |
| Sign-in forms | a throwaway account | |
| Downloads and uploads | save a file, attach a file | |
| Text | emoji, non-Latin scripts | |
| Display scaling | 150% and 200% | |
| Touchpad | scroll, pinch zoom | |
| Stability | 30 minutes of use, note crashes | |
| Rebuild | run `build.cmd` again, note the time | |

## Decide
Switch to WebView2 if the build cannot be made to work in a reasonable time, or if video or
major sites are broken. Otherwise next is stage 3: a small program of our own that hosts a page.

Source for the build steps: https://docs.webkit.org/Ports/WindowsPort.html
