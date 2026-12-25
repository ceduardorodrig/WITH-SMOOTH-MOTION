use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::process::{self, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;

fn log_msg(msg: &str) {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open("/tmp/with-smooth-motion.log")
    {
        let _ = writeln!(file, "[{}] {}", now, msg);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Compositor {
    Hyprland,
    Umbriel,
    None,
}

fn detect_compositor() -> Compositor {
    if env::var("UMBRIEL_SOCKET").is_ok() {
        Compositor::Umbriel
    } else if env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok() {
        Compositor::Hyprland
    } else {
        Compositor::None
    }
}

fn get_umbriel_outputs() -> Vec<String> {
    let Ok(output) = Command::new("umbriel").arg("outputs").output() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with(char::is_whitespace))
        .filter_map(|line| line.split_whitespace().next().map(str::to_string))
        .collect()
}

fn get_umbriel_scanout(out: &str) -> Option<bool> {
    let key = format!("output.{}.direct_scanout", out);
    let output = Command::new("umbriel")
        .args(["config", "get", &key])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    match String::from_utf8_lossy(&output.stdout).trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn get_hyprland_scanout() -> Option<u8> {
    let output = Command::new("hyprctl")
        .args(["getoption", "render:direct_scanout"])
        .output()
        .ok()?;

    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("int:") {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 2 {
                return parts[1].parse::<u8>().ok();
            }
        }
    }
    None
}

fn set_hyprland_scanout(val: u8) {
    let code = format!("hl.config({{ render = {{ direct_scanout = {} }} }})", val);
    let _ = Command::new("hyprctl").args(["eval", &code]).output();
    log_msg(&format!("Hyprland render:direct_scanout set to {}", val));
}

fn set_umbriel_scanout(outputs: &[String], val: Option<bool>) {
    for out in outputs {
        let key = format!("output.{}.direct_scanout", out);
        match val {
            Some(b) => {
                let _ = Command::new("umbriel")
                    .args(["config", "set", &key, if b { "true" } else { "false" }])
                    .output();
                log_msg(&format!("Umbriel {} set to {}", key, b));
            }
            None => {
                let _ = Command::new("umbriel")
                    .args(["config", "unset", &key])
                    .output();
                log_msg(&format!("Umbriel {} unset (restored default)", key));
            }
        }
    }
}

#[derive(Clone)]
enum OriginalScanout {
    Hyprland(u8),
    Umbriel(Vec<(String, Option<bool>)>),
    None,
}

impl OriginalScanout {
    fn capture(compositor: Compositor) -> Self {
        match compositor {
            Compositor::Hyprland => Self::Hyprland(get_hyprland_scanout().unwrap_or(2)),
            Compositor::Umbriel => {
                let states = get_umbriel_outputs()
                    .into_iter()
                    .map(|out| {
                        let orig = get_umbriel_scanout(&out);
                        (out, orig)
                    })
                    .collect();
                Self::Umbriel(states)
            }
            Compositor::None => Self::None,
        }
    }

    fn disable(&self) {
        match self {
            Self::Hyprland(_) => set_hyprland_scanout(0),
            Self::Umbriel(states) => {
                let outs: Vec<String> = states.iter().map(|(o, _)| o.clone()).collect();
                set_umbriel_scanout(&outs, Some(false));
            }
            Self::None => {}
        }
    }

    fn restore(&self) {
        match self {
            Self::Hyprland(val) => set_hyprland_scanout(*val),
            Self::Umbriel(states) => {
                for (out, orig) in states {
                    set_umbriel_scanout(std::slice::from_ref(out), *orig);
                }
            }
            Self::None => {}
        }
    }

    fn enforce_disabled_if_reverted(&self) {
        match self {
            Self::Hyprland(_) => {
                if let Some(val) = get_hyprland_scanout() {
                    if val != 0 {
                        log_msg(&format!(
                            "Watchdog detected Hyprland scanout reverted to {}. Re-applying 0...",
                            val
                        ));
                        set_hyprland_scanout(0);
                    }
                }
            }
            Self::Umbriel(states) => {
                for (out, _) in states {
                    if get_umbriel_scanout(out) != Some(false) {
                        log_msg(&format!(
                            "Watchdog detected Umbriel {} reverted. Re-applying false...",
                            out
                        ));
                        set_umbriel_scanout(std::slice::from_ref(out), Some(false));
                    }
                }
            }
            Self::None => {}
        }
    }
}

const ACTIVE_FILE: &str = "/tmp/with-smooth-motion.active";

fn mark_active(pids: &[u32]) {
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(ACTIVE_FILE)
    {
        for pid in pids {
            let _ = writeln!(file, "{}", pid);
        }
    }
}


fn clear_active() {
    let _ = std::fs::remove_file(ACTIVE_FILE);
}

struct ScanoutGuard {
    original: OriginalScanout,
}

impl Drop for ScanoutGuard {
    fn drop(&mut self) {
        clear_active();
        self.original.restore();
        log_msg("ScanoutGuard drop: scanout restored and active indicator removed");
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("Usage: with-smooth-motion <command> [args...]");
        process::exit(1);
    }

    let compositor = detect_compositor();
    let original = OriginalScanout::capture(compositor);
    log_msg(&format!("Starting command with Smooth Motion: {:?}", args));

    // Install panic hook to ensure active indicator is cleaned up and original scanout restored
    let panic_restore = original.clone();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        clear_active();
        panic_restore.restore();
        log_msg("Panic caught: restored scanout and removed active indicator");
        default_hook(panic_info);
    }));

    let my_pid = process::id();
    mark_active(&[my_pid]);
    original.disable();
    let _guard = ScanoutGuard {
        original: original.clone(),
    };

    let is_running = Arc::new(AtomicBool::new(true));
    let running_watchdog = Arc::clone(&is_running);

    // 2. Watchdog: monitors every 2s whether direct_scanout was reset by workspace switch or reload
    thread::spawn(move || {
        while running_watchdog.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(2));
            if !running_watchdog.load(Ordering::Relaxed) {
                break;
            }
            original.enforce_disabled_if_reverted();
        }
    });

    // 3. Spawn child process with Smooth Motion enabled
    let program = &args[0];
    let program_args = &args[1..];

    let mut child = match Command::new(program)
        .args(program_args)
        .env("NVPRESENT_ENABLE_SMOOTH_MOTION", "1")
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            log_msg(&format!("Failed to spawn '{}': {}", program, e));
            eprintln!("Failed to execute '{}': {}", program, e);
            drop(_guard);
            process::exit(127);
        }
    };

    let child_pid = child.id();
    mark_active(&[my_pid, child_pid]);
    log_msg(&format!("Child process started with PID {}", child_pid));

    // 4. Capture graceful signals and forward them to child
    let running_signals = Arc::clone(&is_running);
    if let Ok(mut signals) = Signals::new([SIGINT, SIGTERM, SIGHUP]) {
        thread::spawn(move || {
            if let Some(sig) = signals.into_iter().next() {
                log_msg(&format!("Received signal {}. Terminating child process PID {}...", sig, child_pid));
                running_signals.store(false, Ordering::SeqCst);
                // Send SIGTERM to child via kill
                let _ = Command::new("kill")
                    .args(["-15", &child_pid.to_string()])
                    .output();
            }
        });
    }

    // 5. Wait for child process to complete
    let status_res = child.wait();
    is_running.store(false, Ordering::SeqCst);

    match status_res {
        Ok(status) => {
            log_msg(&format!("Child process finished with status: {:?}", status));
            drop(_guard);
            if let Some(code) = status.code() {
                process::exit(code);
            } else {
                process::exit(1);
            }
        }
        Err(e) => {
            log_msg(&format!("Failed to wait for child process: {}", e));
            drop(_guard);
            process::exit(1);
        }
    }
}
