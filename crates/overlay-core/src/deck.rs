use std::f64::consts::PI;
use std::rc::Rc;

use crate::math::Spring;
use crate::media::{epoch_now, MediaController};

/// The record as a remote control for whatever the computer is playing.
/// It spins while the music plays (spinning up and coasting down like a platter), and your hand on it
/// winds the actual track forward or back.
pub struct Deck {
    pub media: Rc<dyn MediaController>,
    /// Visual angle of the record (radians, clockwise).
    angle: f64,
    spin: Spring,
    scrubbing: bool,
    scrub_time: f64,
    last_seek_sent: f64,
}

impl Deck {
    pub const RPM: f64 = 12.0;
    /// Radians the record turns per second while playing.
    pub const OMEGA: f64 = Self::RPM / 60.0 * 2.0 * PI;
    /// Seconds of the song one full turn of the record winds through by hand.
    pub const SECONDS_PER_TURN: f64 = 8.0;

    pub fn new(media: Rc<dyn MediaController>) -> Deck {
        Deck { media, angle: 0.0, spin: Spring::new(0.0), scrubbing: false, scrub_time: 0.0, last_seek_sent: 0.0 }
    }

    pub fn duration(&self) -> f64 {
        self.media.duration()
    }
    pub fn is_playing(&self) -> bool {
        self.media.is_playing()
    }
    pub fn position(&self) -> f64 {
        if self.scrubbing {
            self.scrub_time
        } else {
            self.media.elapsed()
        }
    }
    pub fn angle(&self) -> f64 {
        self.angle
    }

    /// The compositor may take over only once the motor has reached cruising speed.
    /// Grabbing the disc or pausing returns authority to the model immediately.
    pub fn steady_spin(&self) -> bool {
        !self.scrubbing && self.is_playing() && (self.spin.x - 1.).abs() < 1e-5 && self.spin.v.abs() < 1e-4
    }

    pub fn advance(&mut self, dt: f64) {
        if self.scrubbing {
            return;
        }
        let playing = self.media.is_playing();
        self.spin.step(if playing { 1.0 } else { 0.0 }, dt, if playing { 4.0 } else { 2.5 }, 1.0);
        self.angle += dt * Self::OMEGA * self.spin.x;
    }

    // MARK: hand on the record

    pub fn grab(&mut self) {
        self.scrubbing = true;
        self.scrub_time = self.media.elapsed();
        self.spin = Spring::new(0.0);
    }

    /// Turn the record by hand (radians, clockwise = forward).
    pub fn turn(&mut self, radians: f64) {
        if !self.scrubbing {
            return;
        }
        self.angle += radians;
        let mut t = self.scrub_time + radians / (2.0 * PI) * Self::SECONDS_PER_TURN;
        let d = self.duration();
        t = if d > 0.0 { t.clamp(0.0, d) } else { t.max(0.0) };
        self.scrub_time = t;
        // Wind the real track as you go, without flooding the player.
        let now = epoch_now();
        if now - self.last_seek_sent > 0.15 {
            self.media.seek(t);
            self.last_seek_sent = now;
        }
    }

    pub fn release(&mut self) {
        if !self.scrubbing {
            return;
        }
        self.scrubbing = false;
        self.media.seek(self.scrub_time);
    }

    // MARK: transport

    pub fn toggle_play(&self) {
        self.media.toggle()
    }
    pub fn next(&self) {
        self.media.next()
    }
    pub fn previous(&self) {
        self.media.previous()
    }
    pub fn seek_by(&self, seconds: f64) {
        self.media.seek(self.media.elapsed() + seconds)
    }
    pub fn seek_to(&self, seconds: f64) {
        self.media.seek(seconds)
    }
}
