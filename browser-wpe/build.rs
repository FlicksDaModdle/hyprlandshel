// The browser prefers the engine built for this machine (engine/build.sh installs it in
// ~/.local/opt/wpe-hs, beside ~/.local/bin where the browser goes), and uses the system's when it is
// not there. LD_LIBRARY_PATH=/usr/lib picks the system's anyway.
fn main() {
    println!("cargo:rustc-link-arg-bin=hyprshell-browser-wpe=-Wl,-rpath,$ORIGIN/../opt/wpe-hs/lib");
}
