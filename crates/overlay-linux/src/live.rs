//! The running parts of MPRIS and monitor audio: they start the programs, and bring what those say
//! back to the main thread. (`mpris.rs` and `monitor_audio.rs` hold what needs no processes.)

use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_channel::Sender;

use crate::mainloop;
use crate::monitor_audio::{Decoder, MonitorAudio, CANDIDATES};
use crate::mpris::{MprisMedia, MprisUpdate, RecordFramer};
use crate::process::{run_capturing, which, StreamingProcess};

// MARK: MPRIS

enum MprisEvent {
    /// Bytes from `playerctl --follow`.
    Followed(Vec<u8>),
    /// The follower exited.
    FollowerExited,
    /// The answer to `playerctl --all-players metadata`.
    Listed(Vec<u8>),
    /// Time to look at the whole list again.
    Tick,
    /// A cover came back (the url it was asked for, its bytes).
    Art(String, Vec<u8>),
    Restart,
}

/// `head`, then the template that makes playerctl print what `MprisUpdate::parse` reads.
fn metadata_args(head: &[&str]) -> Vec<String> {
    head.iter().map(|s| s.to_string()).chain([MprisUpdate::format()]).collect()
}

/// Watches playerctl for the media, on the main loop.
struct Follower {
    media: Weak<MprisMedia>,
    playerctl: PathBuf,
    tx: Sender<MprisEvent>,
    process: Option<StreamingProcess>,
    framer: RecordFramer,
}

impl MprisMedia {
    /// Follows whatever playerctl can see. Needs the GLib main loop running to hear anything.
    pub fn new() -> Rc<MprisMedia> {
        let playerctl = which("playerctl");
        let media = MprisMedia::following(playerctl.clone());
        media.missing.set(playerctl.is_none());
        media
    }

    /// `playerctl` is the program to run (a stand-in, in tests); None builds one that never listens.
    pub fn following(playerctl: Option<PathBuf>) -> Rc<MprisMedia> {
        let media = Rc::new(MprisMedia::with_playerctl(playerctl.clone()));
        let Some(playerctl) = playerctl else { return media };
        let (tx, rx) = async_channel::unbounded();
        let mut follower = Follower { media: Rc::downgrade(&media), playerctl, tx: tx.clone(), process: None, framer: RecordFramer::default() };
        follower.follow();
        mainloop::listen(rx, move |e| follower.handle(e));
        // Following only reports changes; a player that quits says nothing, so look at the whole list now and then.
        mainloop::every(Duration::from_secs(10), move || tx.try_send(MprisEvent::Tick).is_ok());
        media
    }
}

impl Follower {
    /// Follows every player, not just playerctl's pick, which sticks to the first player it sees
    /// even while it is paused and another one plays.
    fn follow(&mut self) {
        self.framer = RecordFramer::default();
        self.sync();
        let args = metadata_args(&["--all-players", "--follow", "metadata", "--format"]);
        let (data, exit) = (self.tx.clone(), self.tx.clone());
        self.process = StreamingProcess::spawn(
            &self.playerctl,
            &args,
            move |d| {
                let _ = data.send_blocking(MprisEvent::Followed(d.to_vec()));
            },
            move || {
                let _ = exit.send_blocking(MprisEvent::FollowerExited);
            },
        );
        if self.process.is_none() {
            self.restart_soon();
        }
    }

    fn restart_soon(&self) {
        let tx = self.tx.clone();
        mainloop::after(Duration::from_secs(2), move || {
            let _ = tx.try_send(MprisEvent::Restart);
        });
    }

    /// Every player's state at once.
    fn sync(&self) {
        let Some(media) = self.media.upgrade() else { return };
        {
            let mut s = media.state.borrow_mut();
            if s.syncing {
                return;
            }
            s.syncing = true;
        }
        let tx = self.tx.clone();
        run_capturing(self.playerctl.clone(), metadata_args(&["--all-players", "metadata", "--format"]),move |out| {
            let _ = tx.send_blocking(MprisEvent::Listed(out));
        });
    }

    /// Returns false when the media is gone, which ends the listening.
    fn handle(&mut self, event: MprisEvent) -> bool {
        let Some(media) = self.media.upgrade() else { return false };
        match event {
            MprisEvent::Followed(d) => self.consume(&media, &d),
            MprisEvent::FollowerExited => {
                self.process = None;
                self.restart_soon();
            }
            MprisEvent::Restart => {
                if self.process.is_none() {
                    self.follow();
                }
            }
            MprisEvent::Tick => self.sync(),
            MprisEvent::Listed(mut out) => {
                media.state.borrow_mut().syncing = false;
                out.push(b'\n');
                let all: Vec<MprisUpdate> =
                    RecordFramer::default().push(&out).into_iter().filter_map(|r| r.and_then(|l| MprisUpdate::parse(&l))).collect();
                media.state.borrow_mut().selection.sync(&all);
                self.apply_chosen(&media);
            }
            MprisEvent::Art(url, data) => {
                media.set_artwork(&url, data);
            }
        }
        true
    }

    fn consume(&mut self, media: &Rc<MprisMedia>, d: &[u8]) {
        for record in self.framer.push(d) {
            let Some(line) = record else {
                self.sync();
                continue;
            };
            let Some(u) = MprisUpdate::parse(&line) else { continue };
            let (before, now) = {
                let mut s = media.state.borrow_mut();
                let before = s.selection.current.clone();
                s.selection.update(&u);
                (before, s.selection.current.clone())
            };
            // Only the chosen player's own news (or a new choice) moves the clock; others' updates don't.
            if now != before || Some(&u.instance) == now.as_ref() {
                self.apply_chosen(media);
            }
        }
    }

    fn apply_chosen(&self, media: &Rc<MprisMedia>) {
        let (chosen, at) = {
            let s = media.state.borrow();
            let chosen = s.selection.chosen().cloned();
            let at = chosen.as_ref().and_then(|c| s.selection.reported_at(&c.instance));
            (chosen, at)
        };
        if let Some(url) = media.apply(chosen.as_ref(), at).fetch_art {
            self.load_art(url);
        }
    }

    fn load_art(&self, url: String) {
        let tx = self.tx.clone();
        if url.starts_with("file://") {
            std::thread::spawn(move || {
                let data = glib::filename_from_uri(&url).ok().and_then(|(p, _)| std::fs::read(p).ok()).unwrap_or_default();
                let _ = tx.send_blocking(MprisEvent::Art(url, data));
            });
        } else if url.starts_with("http://") || url.starts_with("https://") {
            // curl follows redirects and handles TLS; the cover is small, so cap it.
            let Some(curl) = which("curl") else { return };
            let args: Vec<String> =
                ["-sSL", "--max-time", "15", "--max-filesize", "20000000", &url].iter().map(|s| s.to_string()).collect();
            let sent = url.clone();
            run_capturing(curl, args, move |data| {
                let _ = tx.send_blocking(MprisEvent::Art(sent, data));
            });
        }
    }
}

// MARK: monitor audio

enum AudioEvent {
    /// The recorder at `.0` in `CANDIDATES` exited; `.1` says whether it ever delivered audio.
    Exited(usize, bool),
    Start,
}

impl MonitorAudio {
    /// Starts listening to the default output's monitor. Needs the GLib main loop running to restart a recorder that quits.
    pub fn new() -> Rc<MonitorAudio> {
        let audio = MonitorAudio::idle();
        let (tx, rx) = async_channel::unbounded();
        audio.start(&tx);
        let weak = Rc::downgrade(&audio);
        let sender = tx.clone();
        mainloop::listen(rx, move |e| {
            let Some(a) = weak.upgrade() else { return false };
            match e {
                AudioEvent::Exited(index, heard) => {
                    // A recorder that ran but never made a sound isn't the right one for this system.
                    if !heard {
                        a.first.set((index + 1) % CANDIDATES.len());
                    }
                    // Not listening until the next one is heard.
                    a.failed.set(true);
                    *a.recorder.borrow_mut() = None;
                    let tx = sender.clone();
                    mainloop::after(Duration::from_secs(2), move || {
                        let _ = tx.try_send(AudioEvent::Start);
                    });
                }
                AudioEvent::Start => {
                    if a.recorder.borrow().is_none() {
                        a.start(&sender);
                    }
                }
            }
            true
        });
        audio
    }

    fn start(&self, tx: &Sender<AudioEvent>) {
        let n = CANDIDATES.len();
        for k in 0..n {
            let index = (self.first.get() + k) % n;
            let (name, args) = CANDIDATES[index];
            let Some(exe) = which(name) else { continue };
            let ring = self.ring.clone();
            let heard = Arc::new(AtomicBool::new(false));
            let heard_in = heard.clone();
            let heard_here = heard.clone();
            let mut decoder = Decoder::default();
            let tx = tx.clone();
            let recorder = StreamingProcess::spawn(
                &exe,
                args,
                move |d| {
                    heard_in.store(true, Ordering::Relaxed);
                    decoder.push(d, &ring);
                },
                move || {
                    let _ = tx.send_blocking(AudioEvent::Exited(index, heard.load(Ordering::Relaxed)));
                },
            );
            if recorder.is_some() {
                *self.recorder.borrow_mut() = recorder;
                *self.backend.borrow_mut() = Some(name.to_string());
                *self.heard.borrow_mut() = Some(heard_here);
                self.unheard.set(false);
                return;
            }
        }
        // Neither parec nor pw-record is installed, or neither would start.
        self.unheard.set(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mpris::SEPARATOR;
    use overlay_core::{AudioSource, MediaController};
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    /// A stand-in playerctl: `metadata` lists one player; `--follow` prints it once and waits.
    fn fake_playerctl(dir: &std::path::Path, art: &str) -> PathBuf {
        let sep = SEPARATOR;
        let record = format!("Playing{sep}fake.instance1{sep}fake{sep}Fake Song{sep}Fake Band{sep}200000000{sep}5000000{sep}{art}");
        let script = format!(
            "#!/bin/sh\nfor a in \"$@\"; do\n  case \"$a\" in\n    --follow) printf '%s\\n' '{record}'; sleep 30; exit ;;\n    play-pause|next|previous|position) echo \"$@\" >> '{log}'; exit ;;\n  esac\ndone\nprintf '%s\\n' '{record}'\n",
            log = dir.join("calls.log").display()
        );
        let path = dir.join("playerctl");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mo-live-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn follows_a_player_and_drives_it() {
        mainloop::in_own_context(follows_a_player_and_drives_it_inner)
    }

    fn follows_a_player_and_drives_it_inner() {
        let dir = temp_dir("mpris");
        let media = MprisMedia::following(Some(fake_playerctl(&dir, "")));
        assert!(mainloop::spin_until(Duration::from_secs(5), || media.has_track()), "no track arrived");
        assert_eq!(media.info().title, "Fake Song");
        assert_eq!(media.info().artist, "Fake Band");
        assert_eq!(media.app_name().as_deref(), Some("Fake"));
        assert!(media.is_playing());
        assert_eq!(media.duration(), 200.0);
        assert!(media.elapsed() >= 5.0);

        media.toggle();
        media.next();
        media.seek(42.5);
        let log = dir.join("calls.log");
        assert!(mainloop::spin_until(Duration::from_secs(5), || std::fs::read_to_string(&log).map(|s| s.lines().count() >= 3).unwrap_or(false)));
        let calls = std::fs::read_to_string(&log).unwrap();
        // Every command names the player it is for.
        assert!(calls.contains("-p fake.instance1 play-pause"), "{calls}");
        assert!(calls.contains("-p fake.instance1 next"), "{calls}");
        assert!(calls.contains("-p fake.instance1 position 42.500"), "{calls}");
        drop(media);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn loads_a_cover_from_a_file_url() {
        mainloop::in_own_context(loads_a_cover_inner)
    }

    fn loads_a_cover_inner() {
        let dir = temp_dir("art");
        let cover = dir.join("cover.png");
        std::fs::write(&cover, b"not really a png").unwrap();
        let media = MprisMedia::following(Some(fake_playerctl(&dir, &format!("file://{}", cover.display()))));
        assert!(mainloop::spin_until(Duration::from_secs(5), || media.info().artwork.is_some()), "no cover arrived");
        assert_eq!(media.info().artwork.unwrap().data, b"not really a png");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn without_playerctl_nothing_plays() {
        mainloop::in_own_context(|| {
            let media = MprisMedia::following(None);
            assert!(!media.available());
            mainloop::spin(Duration::from_millis(50));
            assert!(!media.has_track());
        })
    }

    #[test]
    fn listens_to_a_recorder_and_fills_the_ring() {
        mainloop::in_own_context(listens_inner)
    }

    fn listens_inner() {
        // A stand-in for parec: four float samples, then it waits.
        let dir = temp_dir("audio");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = bin.join("parec");
        std::fs::write(&script, "#!/bin/sh\nprintf '\\000\\000\\200\\077\\000\\000\\000\\100\\000\\000\\100\\100\\000\\000\\200\\100'\nsleep 30\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let old = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{old}", bin.display()));
        let audio = MonitorAudio::new();
        std::env::set_var("PATH", old);
        assert_eq!(audio.backend().as_deref(), Some("parec"));
        let ok = mainloop::spin_until(Duration::from_secs(5), || {
            let mut out = [0f32; 4];
            audio.latest_samples(&mut out);
            out == [1.0, 2.0, 3.0, 4.0]
        });
        assert!(ok, "samples never arrived");
        let _ = std::fs::remove_dir_all(dir);
    }
}
