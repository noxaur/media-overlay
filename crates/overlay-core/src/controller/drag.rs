use crate::model::tab_layout;
use crate::turntable::DeckKey;
use crate::{vec2, Point, PointerEvent, Side, Vector};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Grab {
    #[default]
    None,
    Window { offset: Vector, mounted: bool },
    Platter { last_angle: f64, press: Vector },
    Tab { side: Side, start_center: Point, item: Option<tab_layout::Item> },
    Arm { start: f64 },
    DeckBody { offset: f64 },
    Pulley,
    /// The physical slot pressed and the key it held then, so a turning cabinet cannot change the action.
    DeckButton { slot: usize, key: DeckKey },
    Volume { last_y: f64 },
}

impl Grab {
    pub(super) fn platter(press: Vector) -> Self {
        Self::Platter { last_angle: press.dy.atan2(press.dx), press }
    }
}

#[derive(Default)]
pub(super) struct Drag {
    pub(super) grab: Grab,
    pub(super) origin: Point,
    pub(super) moved: bool,
    pub(super) velocity: Vector,
    pub(super) last_point: Point,
    last_time: f64,
}

impl Drag {
    pub(super) fn begin(event: PointerEvent) -> Self {
        Self {
            origin: event.location,
            last_point: event.location,
            last_time: event.timestamp,
            ..Self::default()
        }
    }

    pub(super) fn active(&self) -> bool {
        !matches!(self.grab, Grab::None)
    }

    pub(super) fn press_point(&self) -> Option<Vector> {
        match self.grab {
            Grab::Platter { press, .. } => Some(press),
            _ => None,
        }
    }

    pub(super) fn throw_expired(&self, timestamp: f64) -> bool {
        matches!(self.grab, Grab::Window { .. }) && timestamp - self.last_time > 0.08
    }

    // Some compositors coalesce the last motion event into the release.
    pub(super) fn needs_final_sample(&self, point: Point) -> bool {
        matches!(self.grab, Grab::Window { .. } | Grab::Tab { .. }) && point != self.last_point
    }

    pub(super) fn sample(&mut self, event: PointerEvent) {
        let point = event.location;
        self.moved |= point.distance(self.origin) > 3.0;
        let elapsed = (event.timestamp - self.last_time).max(1.0 / 240.0);
        let delta = point - self.last_point;
        self.velocity = vec2(
            self.velocity.dx * 0.6 + (delta.dx / elapsed) * 0.4,
            self.velocity.dy * 0.6 + (delta.dy / elapsed) * 0.4,
        );
        self.last_point = point;
        self.last_time = event.timestamp;
    }
}
