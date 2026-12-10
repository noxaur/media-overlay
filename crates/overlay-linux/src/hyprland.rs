//! Hyprland's IPC and the monitor layout it reports, turned into the core's y-up screen points.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use overlay_core::geom::{pt, Point, Rect};
use serde::Deserialize;

/// A monitor as Hyprland reports it, in its global layout: logical pixels, y down.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct HyprMonitor {
    pub name: String,
    pub x: f64,
    pub y: f64,
    /// Physical pixels.
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    /// 1, 3, 5, 7 turn the output a quarter, so width and height swap.
    pub transform: i64,
    /// Space other layers keep for themselves (bars, docks): left, top, right, bottom, in logical pixels.
    pub reserved: Vec<f64>,
    pub focused: bool,
}

impl Default for HyprMonitor {
    fn default() -> Self {
        HyprMonitor {
            name: String::new(),
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            scale: 1.0,
            transform: 0,
            reserved: vec![0.0; 4],
            focused: false,
        }
    }
}

impl HyprMonitor {
    pub fn new(name: &str, x: f64, y: f64, width: f64, height: f64) -> HyprMonitor {
        HyprMonitor { name: name.into(), x, y, width, height, ..HyprMonitor::default() }
    }

    /// The monitor in the global layout, logical pixels, y down.
    pub fn logical_frame(&self) -> Rect {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        let rotated = self.transform % 2 == 1;
        let (w, h) = if rotated { (self.height / s, self.width / s) } else { (self.width / s, self.height / s) };
        Rect::new(self.x, self.y, w.round(), h.round())
    }

    /// Reserved space, read safely: left, top, right, bottom.
    pub fn insets(&self) -> (f64, f64, f64, f64) {
        let r = |i: usize| self.reserved.get(i).copied().unwrap_or(0.0);
        (r(0), r(1), r(2), r(3))
    }

    pub fn parse(json: &[u8]) -> Vec<HyprMonitor> {
        serde_json::from_slice(json).unwrap_or_default()
    }
}

/// Hyprland's IPC socket: one request per connection, as hyprctl does it.
pub struct HyprlandIpc {
    pub socket_path: PathBuf,
}

impl HyprlandIpc {
    /// None when not running under Hyprland.
    pub fn new(env: &HashMap<String, String>) -> Option<HyprlandIpc> {
        let sig = env.get("HYPRLAND_INSTANCE_SIGNATURE").filter(|s| !s.is_empty())?;
        let runtime = env.get("XDG_RUNTIME_DIR").cloned().unwrap_or_else(|| format!("/run/user/{}", unsafe { libc::getuid() }));
        let modern = PathBuf::from(format!("{runtime}/hypr/{sig}/.socket.sock"));
        let legacy = PathBuf::from(format!("/tmp/hypr/{sig}/.socket.sock"));
        [modern, legacy].into_iter().find(|p| p.exists()).map(|socket_path| HyprlandIpc { socket_path })
    }

    pub fn current() -> Option<HyprlandIpc> {
        HyprlandIpc::new(&std::env::vars().collect())
    }

    /// Sends `command` (e.g. "j/monitors") and returns the whole reply. Gives up after `timeout` seconds.
    pub fn request(&self, command: &str, timeout: f64) -> Option<Vec<u8>> {
        request_at(&self.socket_path, command, Duration::from_secs_f64(timeout))
    }

    /// The pointer in the global layout (logical pixels, y down).
    pub fn cursor_position(&self) -> Option<Point> {
        parse_cursor(&self.request("j/cursorpos", 0.05)?)
    }

    pub fn monitors(&self) -> Vec<HyprMonitor> {
        self.request("j/monitors", 0.2).map(|d| HyprMonitor::parse(&d)).unwrap_or_default()
    }

    /// Runs Lua in a Lua-configured Hyprland (`hyprctl eval`); returns Hyprland's reply ("ok" on success).
    pub fn eval(&self, lua: &str) -> String {
        self.text(&format!("eval {lua}"))
    }

    /// Runs `hyprctl keyword <name> <value>`; returns Hyprland's reply ("ok" on success).
    pub fn keyword(&self, name: &str, value: &str) -> String {
        self.text(&format!("keyword {name} {value}"))
    }

    fn text(&self, command: &str) -> String {
        self.request(command, 0.2).map(|d| String::from_utf8_lossy(&d).into_owned()).unwrap_or_default()
    }
}

fn request_at(path: &Path, command: &str, timeout: Duration) -> Option<Vec<u8>> {
    let mut s = UnixStream::connect(path).ok()?;
    s.set_read_timeout(Some(timeout)).ok()?;
    s.set_write_timeout(Some(timeout)).ok()?;
    s.write_all(command.as_bytes()).ok()?;
    let mut reply = Vec::new();
    // A timeout or reset ends the read; whatever came before it is the reply.
    let _ = s.read_to_end(&mut reply);
    Some(reply)
}

pub fn parse_cursor(json: &[u8]) -> Option<Point> {
    #[derive(Deserialize)]
    struct Pos {
        x: f64,
        y: f64,
    }
    let p: Pos = serde_json::from_slice(json).ok()?;
    Some(pt(p.x, p.y))
}

/// Turns Hyprland's y-down layout into the core's y-up screen points and back.
/// The core's origin sits at the bottom of the lowest monitor, so every y stays positive.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ScreenSpace {
    pub monitors: Vec<HyprMonitor>,
    /// The y-down coordinate that becomes y = 0.
    pub bottom: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub monitor: HyprMonitor,
    /// Core coordinates (y up).
    pub frame: Rect,
    pub visible: Rect,
    /// Bottom edge of a bar along the top, in core coordinates.
    pub bar_bottom: Option<f64>,
}

impl ScreenSpace {
    pub fn new(monitors: Vec<HyprMonitor>) -> ScreenSpace {
        let bottom = monitors.iter().map(|m| m.logical_frame().max_y()).fold(f64::NEG_INFINITY, f64::max);
        ScreenSpace { bottom: if bottom.is_finite() { bottom } else { 0.0 }, monitors }
    }

    /// Flips a point between the y-down layout and core coordinates (y up); the flip is its own inverse.
    pub fn to_core(&self, p: Point) -> Point {
        pt(p.x, self.bottom - p.y)
    }

    pub fn rect_to_core(&self, r: Rect) -> Rect {
        Rect::new(r.x, self.bottom - r.max_y(), r.width, r.height)
    }

    /// Bars and docks shrink the visible frame; a bar along the top becomes the menu bar.
    pub fn screens(&self) -> Vec<Screen> {
        self.monitors
            .iter()
            .map(|m| {
                let f = m.logical_frame();
                let (left, top, right, bottom) = m.insets();
                let visible = Rect::new(
                    f.min_x() + left,
                    f.min_y() + top,
                    (f.width - left - right).max(0.0),
                    (f.height - top - bottom).max(0.0),
                );
                let bar_bottom = (top > 0.0).then(|| self.bottom - (f.min_y() + top));
                Screen { monitor: m.clone(), frame: self.rect_to_core(f), visible: self.rect_to_core(visible), bar_bottom }
            })
            .collect()
    }

    /// The monitor holding the y-down point `p`, or the nearest.
    pub fn monitor_containing(&self, p: Point) -> Option<&HyprMonitor> {
        if let Some(m) = self.monitors.iter().find(|m| m.logical_frame().contains(p)) {
            return Some(m);
        }
        let dist = |m: &HyprMonitor| {
            let f = m.logical_frame();
            (f.mid_x() - p.x).hypot(f.mid_y() - p.y)
        };
        self.monitors.iter().min_by(|a, b| dist(a).total_cmp(&dist(b)))
    }

    /// The monitor a layer surface centred on `center` (y down) should be on. A layer surface shows on one output
    /// only, so stay on `current` until the centre is more than `margin` outside it: a record tucked into an
    /// edge shared with a neighbouring monitor then stays on its own side.
    pub fn monitor_for(&self, center: Point, current: Option<&str>, margin: f64) -> Option<&HyprMonitor> {
        let candidate = self.monitor_containing(center);
        let mine = current.and_then(|c| self.monitors.iter().find(|m| m.name == c));
        match (mine, candidate) {
            (Some(mine), Some(cand)) if cand.name != mine.name => {
                let f = mine.logical_frame();
                let outside = (f.min_x() - center.x).max(0.0).max(center.x - f.max_x())
                    + (f.min_y() - center.y).max(0.0).max(center.y - f.max_y());
                if outside > margin {
                    Some(cand)
                } else {
                    Some(mine)
                }
            }
            _ => candidate,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The monitors on the machine this was built on: a 1.25× laptop-sized panel in the middle, one either side.
    const JSON: &str = r#"
    [{"id":0,"name":"HDMI-A-1","x":-1920,"y":80,"width":1920,"height":1200,"scale":1.00,"transform":0,"reserved":[0,26,0,0],"focused":false},
     {"id":1,"name":"DP-1","x":2048,"y":0,"width":1920,"height":1080,"scale":1.00,"transform":0,"reserved":[0,26,0,0],"focused":false},
     {"id":2,"name":"DP-2","x":0,"y":0,"width":2560,"height":1440,"scale":1.25,"transform":0,"reserved":[0,26,0,0],"focused":true}]
    "#;

    fn space() -> ScreenSpace {
        ScreenSpace::new(HyprMonitor::parse(JSON.as_bytes()))
    }

    #[test]
    fn parses_hyprctl_monitors() {
        let s = space();
        let names: Vec<&str> = s.monitors.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["HDMI-A-1", "DP-1", "DP-2"]);
        // Hyprland gives physical pixels; the layout is in logical ones.
        assert_eq!(s.monitors[2].logical_frame(), Rect::new(0.0, 0.0, 2048.0, 1152.0));
        assert!(s.monitors[2].focused);
    }

    #[test]
    fn garbage_is_no_monitors() {
        assert!(HyprMonitor::parse(b"not json").is_empty());
        assert!(HyprMonitor::parse(b"").is_empty());
    }

    #[test]
    fn flips_to_y_up() {
        let s = space();
        // The lowest monitor bottom (HDMI-A-1, 80 + 1200) becomes y = 0.
        assert_eq!(s.bottom, 1280.0);
        assert_eq!(s.to_core(pt(10.0, 0.0)), pt(10.0, 1280.0));
        assert_eq!(s.to_core(s.to_core(pt(5.0, 7.0))), pt(5.0, 7.0));
    }

    #[test]
    fn bar_becomes_the_menu_bar() {
        let s = space().screens()[2].clone();
        assert_eq!(s.frame, Rect::new(0.0, 128.0, 2048.0, 1152.0));
        assert_eq!(s.visible, Rect::new(0.0, 128.0, 2048.0, 1126.0));
        assert_eq!(s.bar_bottom, Some(1280.0 - 26.0));
    }

    #[test]
    fn rotated_monitor_swaps_sides() {
        let m = HyprMonitor { transform: 1, ..HyprMonitor::new("X", 0.0, 0.0, 1920.0, 1080.0) };
        assert_eq!(m.logical_frame().size(), overlay_core::Size::new(1080.0, 1920.0));
    }

    #[test]
    fn tucked_record_stays_on_its_monitor() {
        let s = space();
        // Tucked past DP-2's right edge, the centre is 128 px into DP-1: the surface stays on DP-2.
        assert_eq!(s.monitor_for(pt(2176.0, 500.0), Some("DP-2"), 160.0).unwrap().name, "DP-2");
        // Dragged well onto DP-1, it moves over.
        assert_eq!(s.monitor_for(pt(2400.0, 500.0), Some("DP-2"), 160.0).unwrap().name, "DP-1");
        // With no current monitor, the one under the centre.
        assert_eq!(s.monitor_for(pt(2176.0, 500.0), None, 160.0).unwrap().name, "DP-1");
    }

    #[test]
    fn no_monitors_is_an_empty_space() {
        let s = ScreenSpace::new(vec![]);
        assert_eq!(s.bottom, 0.0);
        assert!(s.screens().is_empty() && s.monitor_containing(pt(0.0, 0.0)).is_none());
    }

    #[test]
    fn cursor_reply() {
        assert_eq!(parse_cursor(br#"{"x":1200,"y":340}"#), Some(pt(1200.0, 340.0)));
        assert_eq!(parse_cursor(br#"{"x":1.5,"y":0.25}"#), Some(pt(1.5, 0.25)));
        assert_eq!(parse_cursor(b"nope"), None);
    }

    #[test]
    fn talks_over_a_unix_socket() {
        use std::os::unix::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("mo-hypr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut buf = [0u8; 64];
            let n = c.read(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"j/cursorpos");
            c.write_all(br#"{"x":7,"y":9}"#).unwrap();
        });
        let ipc = HyprlandIpc { socket_path: path.clone() };
        assert_eq!(ipc.cursor_position(), Some(pt(7.0, 9.0)));
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
