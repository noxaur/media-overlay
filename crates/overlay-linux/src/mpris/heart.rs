//! MPRIS has no library command. Address the Spotify window directly, even
//! when the keyboard focus belongs to another application.
use crate::hyprland::HyprlandIpc;
use serde::Deserialize;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Wayland(u64),
    X11(Window),
}

fn spotify(class: &str) -> bool {
    class.eq_ignore_ascii_case("spotify") || class.eq_ignore_ascii_case("com.spotify.Client")
}

#[derive(Deserialize)]
struct Client {
    address: String,
    class: String,
    pid: i64,
    xwayland: bool,
}

// Flatpak's session bus connection belongs to xdg-dbus-proxy. In that
// case require a unique Spotify window instead of matching the proxy PID.
fn unique<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn matching_client(clients: &[Client], pid: Option<u32>) -> Option<&Client> {
    unique(clients.iter().filter(|c| spotify(&c.class) && pid.is_none_or(|p| c.pid == i64::from(p))))
}

fn native(client: &Client) -> Option<Target> {
    if client.xwayland {
        return None;
    }
    let address = u64::from_str_radix(client.address.strip_prefix("0x")?, 16).ok()?;
    Some(Target::Wayland(address))
}

pub(super) fn locate(owner: u32, ipc: Option<&HyprlandIpc>, send: Option<Target>) -> Option<Target> {
    let proxy = std::fs::read_to_string(format!("/proc/{owner}/comm")).is_ok_and(|s| s.trim() == "xdg-dbus-proxy");
    let pid = (!proxy).then_some(owner);
    if let Some(ipc) = ipc {
        let clients: Vec<Client> = serde_json::from_slice(&ipc.request("j/clients", 0.2)?).ok()?;
        if let Some(Target::Wayland(address)) = native(matching_client(&clients, pid)?) {
            if send == Some(Target::Wayland(address)) {
                // Probe before dispatch. A retry after a lost reply could undo the toggle.
                if ipc.eval("assert(hl.dsp.send_shortcut)").trim() == "ok" {
                    ipc.eval(&format!(r#"hl.dispatch(hl.dsp.send_shortcut({{mods="ALT SHIFT", key="B", window="address:0x{address:x}"}}))"#));
                } else {
                    ipc.request(&format!("dispatch sendshortcut ALT SHIFT,B,address:0x{address:x}"), 0.2);
                }
            }
            return Some(Target::Wayland(address));
        }
    }
    x11(pid, send)
}

// Hyprland's dispatcher can deliver a shortcut to the focused XWayland
// client instead. XSendEvent explicitly names the recipient for both events.
fn x11(pid: Option<u32>, send: Option<Target>) -> Option<Target> {
    let (conn, screen) = x11rb::connect(None).ok()?;
    let setup = conn.setup();
    let root = setup.roots.get(screen)?.root;
    let atom = |name: &[u8]| Some(conn.intern_atom(true, name).ok()?.reply().ok()?.atom);
    let property = |window, key, ty| conn.get_property(false, window, key, ty, 0, 4096).ok()?.reply().ok();
    let clients = property(root, atom(b"_NET_CLIENT_LIST")?, AtomEnum::WINDOW)?;
    let pid_atom = atom(b"_NET_WM_PID")?;
    let window = unique(clients.value32()?.filter_map(|w| {
        let class = property(w, AtomEnum::WM_CLASS.into(), AtomEnum::STRING)?;
        let class = class.value.split(|b| *b == 0).nth(1)?;
        if !spotify(std::str::from_utf8(class).ok()?) {
            return None;
        }
        if let Some(pid) = pid {
            let owner = property(w, pid_atom, AtomEnum::CARDINAL)?;
            if owner.value32()?.next()? != pid {
                return None;
            }
        }
        Some(w)
    }))?;
    if send == Some(Target::X11(window)) {
        let first = setup.min_keycode;
        let map = conn.get_keyboard_mapping(first, setup.max_keycode - first + 1).ok()?.reply().ok()?;
        let index = map.keysyms.chunks(usize::from(map.keysyms_per_keycode).max(1)).position(|row| row[0] == u32::from(b'b'))?;
        let mut key = KeyPressEvent {
            response_type: KEY_PRESS_EVENT, detail: first + index as u8, sequence: 0,
            time: x11rb::CURRENT_TIME, root, event: window, child: 0,
            root_x: 0, root_y: 0, event_x: 0, event_y: 0,
            state: KeyButMask::MOD1 | KeyButMask::SHIFT, same_screen: true,
        };
        // Spotify ignores the shortcut while its Chromium view is blurred.
        // Notify only this window, without moving the user's keyboard focus.
        // Queue the whole sequence before checking replies so a failed key
        // request doesn't skip the matching FocusOut.
        let background = conn.get_input_focus().ok()?.reply().ok()?.focus != window;
        let focus = |response_type| conn.send_event(false, window, EventMask::FOCUS_CHANGE, FocusInEvent {
            response_type, detail: NotifyDetail::NONLINEAR, sequence: 0,
            event: window, mode: NotifyMode::NORMAL,
        });
        let enter = background.then(|| focus(FOCUS_IN_EVENT)).transpose().ok()?;
        let press = conn.send_event(false, window, EventMask::KEY_PRESS, key).ok()?;
        key.response_type = KEY_RELEASE_EVENT;
        let release = conn.send_event(false, window, EventMask::KEY_RELEASE, key).ok()?;
        let leave = background.then(|| focus(FOCUS_OUT_EVENT)).transpose().ok()?;
        for request in enter.into_iter().chain([press, release]).chain(leave) {
            request.check().ok()?;
        }
    }
    Some(Target::X11(window))
}

#[test]
fn proxy_requires_a_unique_spotify_window_and_xwayland_never_uses_dispatch() {
    let mut clients = vec![Client { address: "0xabc".into(), class: "com.spotify.Client".into(), pid: 42, xwayland: false }];
    assert_eq!(matching_client(&clients, Some(99)).and_then(native), None);
    assert_eq!(matching_client(&clients, None).and_then(native), Some(Target::Wayland(0xabc)));
    clients.push(Client { address: "0xdef".into(), class: "Spotify".into(), pid: 43, xwayland: true });
    assert_eq!(matching_client(&clients, None).and_then(native), None);
    assert_eq!(matching_client(&clients, Some(43)).and_then(native), None);
}
