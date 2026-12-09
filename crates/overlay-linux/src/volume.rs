//! The default output's volume, for the turntable's knob: WirePlumber's `wpctl` when there is one, PulseAudio's
//! `pactl` otherwise (PipeWire answers both). Both run on worker threads, so the main loop never waits on a
//! process: `level` returns the last value read, and `set` hands the newest one to a writer that skips what
//! a quick turn of the knob has already passed.

use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use overlay_core::OutputVolume;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Wpctl,
    Pactl,
}

impl Tool {
    /// The program and arguments that print the default output's volume.
    fn get(self) -> (&'static str, [&'static str; 2]) {
        match self {
            Tool::Wpctl => ("wpctl", ["get-volume", "@DEFAULT_AUDIO_SINK@"]),
            Tool::Pactl => ("pactl", ["get-sink-volume", "@DEFAULT_SINK@"]),
        }
    }
}

fn detect() -> Option<Tool> {
    [Tool::Wpctl, Tool::Pactl].into_iter().find(|tool| {
        let (program, args) = tool.get();
        Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    })
}

/// "Volume: 0.45" or "Volume: 0.45 [MUTED]" → 0.45.
pub fn parse_wpctl(out: &str) -> Option<f64> {
    let v: f64 = out.split_whitespace().nth(1)?.parse().ok()?;
    Some(v.clamp(0.0, 1.0))
}

/// "Volume: front-left: 29491 /  45% / -20.00 dB, ..." → 0.45 (the first channel's percentage).
pub fn parse_pactl(out: &str) -> Option<f64> {
    let pct = out.split('/').find(|part| part.trim().ends_with('%'))?;
    let v: f64 = pct.trim().trim_end_matches('%').trim().parse().ok()?;
    Some((v / 100.0).clamp(0.0, 1.0))
}

fn read(tool: Tool) -> Option<f64> {
    let (program, args) = tool.get();
    let out = Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    match tool {
        Tool::Wpctl => parse_wpctl(&text),
        Tool::Pactl => parse_pactl(&text),
    }
}

fn write(tool: Tool, level: f64) {
    let _ = match tool {
        Tool::Wpctl => Command::new("wpctl").args(["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &format!("{level:.3}")]).status(),
        Tool::Pactl => Command::new("pactl").args(["set-sink-volume", "@DEFAULT_SINK@", &format!("{:.0}%", level * 100.0)]).status(),
    };
}

pub struct SystemVolume {
    level: Arc<Mutex<Option<f64>>>,
    writer: Option<Sender<f64>>,
}

impl SystemVolume {
    /// None when there is no tool to ask (the knob is then drawn without a level).
    pub fn new() -> SystemVolume {
        let level = Arc::new(Mutex::new(None));
        let Some(tool) = detect() else { return SystemVolume { level, writer: None } };
        *level.lock().unwrap() = read(tool);

        // Follows the volume as the keyboard keys and other apps move it.
        let shared = Arc::downgrade(&level);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(400));
            let Some(level) = shared.upgrade() else { return };
            if let Some(v) = read(tool) {
                *level.lock().unwrap() = Some(v);
            }
        });

        let (tx, rx) = channel::<f64>();
        std::thread::spawn(move || {
            while let Ok(mut v) = rx.recv() {
                // Only the newest of a quick run of turns is worth a process.
                while let Ok(newer) = rx.try_recv() {
                    v = newer;
                }
                write(tool, v);
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        SystemVolume { level, writer: Some(tx) }
    }
}

impl Default for SystemVolume {
    fn default() -> Self {
        SystemVolume::new()
    }
}

impl OutputVolume for SystemVolume {
    fn level(&self) -> Option<f64> {
        *self.level.lock().unwrap()
    }

    fn set(&self, level: f64) {
        let level = level.clamp(0.0, 1.0);
        *self.level.lock().unwrap() = Some(level);
        if let Some(w) = &self.writer {
            let _ = w.send(level);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_wpctl_output() {
        assert_eq!(parse_wpctl("Volume: 0.45\n"), Some(0.45));
        assert_eq!(parse_wpctl("Volume: 0.30 [MUTED]\n"), Some(0.30));
        assert_eq!(parse_wpctl("Volume: 1.20\n"), Some(1.0));
        assert_eq!(parse_wpctl(""), None);
    }

    #[test]
    fn reads_pactl_output() {
        let out = "Volume: front-left: 29491 /  45% / -20.00 dB,   front-right: 29491 /  45% / -20.00 dB\n        balance 0.00\n";
        assert_eq!(parse_pactl(out), Some(0.45));
        assert_eq!(parse_pactl("nothing"), None);
    }
}
