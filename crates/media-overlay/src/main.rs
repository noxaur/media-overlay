//! Composition root: picks the platform adapter and wires it to the shared core and the presentation layer.

mod common;
#[cfg(target_os = "macos")]
mod mac_app;
#[cfg(target_os = "linux")]
mod linux_app;

fn main() {
    #[cfg(target_os = "macos")]
    mac_app::main();
    #[cfg(target_os = "linux")]
    linux_app::main();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    compile_error!("Media Overlay has adapters for macOS and Linux only");
}
