//! The default output's volume, for the turntable's knob: WirePlumber's `wpctl` when there is one, PulseAudio's
//! `pactl` otherwise (PipeWire answers both). One worker thread runs them, so the main loop never waits on a process:
//! `level` returns the last value read, and `set` hands the newest one to the worker, which skips what a quick turn of
//! the knob has already passed and otherwise reads the volume again a few times a second, as the keyboard keys and
//! other apps move it.

use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};

/// The level shown, and how many times the knob has set it (a read started before a turn mustn't undo it).
type Level = Arc<Mutex<(Option<f64>, u64)>>;
use std::time::Duration;

use overlay_core::OutputVolume;

/// "Volume: 0.45" or "Volume: 0.45 [MUTED]" → 0.45.
pub fn parse_wpctl(out: &str) -> Option<f64> {
    Some(out.split_whitespace().nth(1)?.parse::<f64>().ok()?.clamp(0.0, 1.0))
}

/// "Volume: front-left: 29491 /  45% / -20.00 dB, ..." → 0.45 (the first channel's percentage).
pub fn parse_pactl(out: &str) -> Option<f64> {
    let pct = out.split('/').find(|part| part.trim().ends_with('%'))?;
    Some((pct.trim().trim_end_matches('%').trim().parse::<f64>().ok()? / 100.0).clamp(0.0, 1.0))
}

/// The default output's volume as `wpctl` (or else `pactl`) reads it; None when it isn't there or makes no sense.
fn read(wpctl: bool) -> Option<f64> {
    let (program, args, parse): (_, _, fn(&str) -> Option<f64>) = match wpctl {
        true => ("wpctl", ["get-volume", "@DEFAULT_AUDIO_SINK@"], parse_wpctl),
        false => ("pactl", ["get-sink-volume", "@DEFAULT_SINK@"], parse_pactl),
    };
    let out = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| parse(&String::from_utf8_lossy(&out.stdout))).flatten()
}

fn write(wpctl: bool, level: f64) {
    let _ = match wpctl {
        true => Command::new("wpctl").args(["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &format!("{level:.3}")]).status(),
        false => Command::new("pactl").args(["set-sink-volume", "@DEFAULT_SINK@", &format!("{:.0}%", level * 100.0)]).status(),
    };
}

pub struct SystemVolume {
    level: Level,
    writer: Option<Sender<f64>>,
}

impl SystemVolume {
    /// Without a tool to ask, the knob is drawn without a level.
    pub fn new() -> SystemVolume {
        let first = [true, false].into_iter().find_map(|wpctl| read(wpctl).map(|v| (wpctl, v)));
        let level: Level = Arc::new(Mutex::new((first.map(|f| f.1), 0)));
        let Some((wpctl, _)) = first else { return SystemVolume { level, writer: None } };
        let (tx, rx) = channel::<f64>();
        let shared = level.clone();
        std::thread::spawn(move || loop {
            match rx.recv_timeout(Duration::from_millis(400)) {
                Ok(mut v) => {
                    // Only the newest of a quick run of turns is worth a process.
                    while let Ok(newer) = rx.try_recv() {
                        v = newer;
                    }
                    write(wpctl, v);
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(RecvTimeoutError::Timeout) => {
                    let turns = shared.lock().unwrap().1;
                    let v = read(wpctl);
                    let mut l = shared.lock().unwrap();
                    if v.is_some() && l.1 == turns {
                        l.0 = v;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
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
        self.level.lock().unwrap().0
    }

    fn set(&self, level: f64) {
        let level = level.clamp(0.0, 1.0);
        let mut l = self.level.lock().unwrap();
        *l = (Some(level), l.1 + 1);
        drop(l);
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
