#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Lumo Desktop 目前支持 macOS");
}
#[cfg(target_os = "macos")]
mod launch;
#[cfg(target_os = "macos")]
mod windows;
#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    windows::run()
}
