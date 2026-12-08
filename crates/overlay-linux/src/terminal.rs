//! The record in a terminal, for sessions with no layer-shell (or no display at all): now playing, a spectrum
//! and a few one-letter commands. Plain text in, plain text out, so it is tested on every OS.

use overlay_core::{clock, Model};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    PlayPause,
    Next,
    Previous,
    Forward,
    Back,
    Quit,
}

/// p (or just Enter), n, b, f, r, q. Anything else is ignored.
pub fn parse(line: &str) -> Option<Command> {
    match line.trim() {
        "p" | "" => Some(Command::PlayPause),
        "n" => Some(Command::Next),
        "b" => Some(Command::Previous),
        "f" => Some(Command::Forward),
        "r" => Some(Command::Back),
        "q" => Some(Command::Quit),
        _ => None,
    }
}

/// Runs a command on the model's deck. True when it asked to quit.
pub fn apply(c: Command, m: &Model) -> bool {
    match c {
        Command::PlayPause => m.deck.toggle_play(),
        Command::Next => m.deck.next(),
        Command::Previous => m.deck.previous(),
        Command::Forward => m.deck.seek_by(10.0),
        Command::Back => m.deck.seek_by(-10.0),
        Command::Quit => return true,
    }
    false
}

const BARS: [char; 9] = [' ', '\u{2581}', '\u{2582}', '\u{2583}', '\u{2584}', '\u{2585}', '\u{2586}', '\u{2587}', '\u{2588}'];
const SPINNER: [char; 4] = ['\u{25D0}', '\u{25D3}', '\u{25D1}', '\u{25D2}'];

/// One line: spinner, play state, track, time, and a 16-band meter.
pub fn status_line(m: &Model) -> String {
    let d = &m.deck;
    let title = [m.info.title.as_str(), m.info.artist.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" \u{2014} ");
    let meter: String = (0..16)
        .map(|i| {
            let v = f64::from(m.analyzer.band(f64::from(i) / 15.0));
            BARS[((v * 8.99) as usize).min(8)]
        })
        .collect();
    let quarter = (m.disc_angle / (std::f64::consts::PI / 2.0)).floor() as i64;
    let spinner = SPINNER[quarter.rem_euclid(4) as usize];
    let time = if d.duration() > 0.0 { format!("{} / {}", clock(d.position()), clock(d.duration())) } else { clock(d.position()) };
    let shown: String = title.chars().take(48).collect();
    format!("{spinner} {} {shown}  {time}  {meter}", if d.is_playing() { "\u{25B6}" } else { "\u{275A}\u{275A}" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    use overlay_core::{MediaController, NullMedia, SilentAudio, TrackInfo};

    #[test]
    fn commands_are_single_letters() {
        assert_eq!(parse("p"), Some(Command::PlayPause));
        assert_eq!(parse(""), Some(Command::PlayPause));
        assert_eq!(parse("  n \n"), Some(Command::Next));
        assert_eq!(parse("b"), Some(Command::Previous));
        assert_eq!(parse("f"), Some(Command::Forward));
        assert_eq!(parse("r"), Some(Command::Back));
        assert_eq!(parse("q"), Some(Command::Quit));
        assert_eq!(parse("play"), None);
    }

    /// A player that counts what it is told.
    #[derive(Default)]
    struct Spy {
        toggled: Cell<u32>,
        nexts: Cell<u32>,
        previous: Cell<u32>,
        seeks: Cell<f64>,
    }

    impl MediaController for Spy {
        fn info(&self) -> TrackInfo {
            TrackInfo { title: "Song".into(), artist: "Band".into(), artwork: None }
        }
        fn app_name(&self) -> Option<String> {
            None
        }
        fn is_playing(&self) -> bool {
            true
        }
        fn duration(&self) -> f64 {
            200.0
        }
        fn elapsed(&self) -> f64 {
            75.0
        }
        fn toggle(&self) {
            self.toggled.set(self.toggled.get() + 1);
        }
        fn next(&self) {
            self.nexts.set(self.nexts.get() + 1);
        }
        fn previous(&self) {
            self.previous.set(self.previous.get() + 1);
        }
        fn seek(&self, s: f64) {
            self.seeks.set(s);
        }
        fn show_app(&self) {}
    }

    #[test]
    fn commands_drive_the_player() {
        let spy = Rc::new(Spy::default());
        let m = Model::new(spy.clone(), Rc::new(SilentAudio));
        assert!(!apply(Command::PlayPause, &m));
        assert!(!apply(Command::Next, &m));
        assert!(!apply(Command::Previous, &m));
        assert_eq!((spy.toggled.get(), spy.nexts.get(), spy.previous.get()), (1, 1, 1));
        assert!(!apply(Command::Forward, &m));
        assert_eq!(spy.seeks.get(), 85.0);
        assert!(!apply(Command::Back, &m));
        assert_eq!(spy.seeks.get(), 65.0);
        assert!(apply(Command::Quit, &m));
    }

    #[test]
    fn the_status_line_shows_the_track_and_time() {
        let mut m = Model::new(Rc::new(Spy::default()), Rc::new(SilentAudio));
        m.tick(1.0 / 60.0, overlay_core::Vector::ZERO, None, None);
        let line = status_line(&m);
        assert!(line.contains("Song \u{2014} Band"), "{line}");
        assert!(line.contains("1:15 / 3:20"), "{line}");
        assert!(line.contains('\u{25B6}'), "{line}");
        // Sixteen meter cells at the end.
        assert_eq!(line.chars().rev().take(16).count(), 16);
    }

    #[test]
    fn nothing_playing_has_no_time_range() {
        let mut m = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
        m.tick(1.0 / 60.0, overlay_core::Vector::ZERO, None, None);
        let line = status_line(&m);
        assert!(line.contains("0:00"), "{line}");
        assert!(!line.contains(" / "), "{line}");
    }
}
