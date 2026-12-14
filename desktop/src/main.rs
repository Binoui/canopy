#[cfg(target_os = "linux")]
mod app;

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    app::run()
}

#[cfg(not(target_os = "linux"))]
compile_error!("Canopy needs a native CEF launcher and desktop services for this platform.");
