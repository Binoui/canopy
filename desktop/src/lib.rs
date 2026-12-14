pub mod page;
pub mod profile;

#[cfg(target_os = "linux")]
use std::time::Instant;

// GPUI 0.3.0 detaches this worker. On NVIDIA 620.85.02 its final Vulkan
// device release can race the driver's process-exit handlers. The kernel
// truncates task names to 15 bytes. Only wait while our own worker exists.
#[cfg(target_os = "linux")]
pub fn wait_for_atlas() {
    use std::{fs, thread, time::Duration};
    let start = Instant::now();
    while let Ok(tasks) = fs::read_dir("/proc/self/task") {
        let running = tasks.flatten().any(|task| {
            fs::read_to_string(task.path().join("comm"))
                .is_ok_and(|name| name.trim_end() == "wgpu-atlas-recl")
        });
        if !running {
            return;
        }
        if start.elapsed() > Duration::from_secs(2) {
            eprintln!("GPUI atlas worker still active after shutdown");
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

pub fn key_input(stroke: &gpui::Keystroke) -> Option<String> {
    let token = match stroke.key.as_str() {
        "enter" | "backspace" | "escape" | "tab" | "left" | "right" | "up" | "down" => {
            stroke.key.clone()
        }
        "space" => "32".to_string(),
        _ => {
            let text = stroke.key_char.as_ref()?;
            let ch = text.chars().next().filter(|ch| !ch.is_control())?;
            (ch as u32).to_string()
        }
    };
    Some(format!("key {token}"))
}
