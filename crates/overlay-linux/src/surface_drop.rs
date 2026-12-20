//! Negotiate a copy without reading the clipboard or requesting data before a drop.
use crate::{
    layer_shell::{Event, Window},
    runtime::DispatchState,
};
use overlay_core::{platform::with_input, spotify::SpotifyDrop};
use std::{
    collections::HashMap,
    io::Read,
    os::fd::AsFd,
    rc::{Rc, Weak},
    sync::Mutex,
    time::Duration,
};
use wayland_client::{
    globals::GlobalList,
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_seat::WlSeat,
    },
    Connection, Dispatch, Proxy, QueueHandle,
};

pub const FORMATS: &[&str] = &["text/uri-list", "text/x-moz-url", "text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
const LIMIT: usize = 8192;

type Q = QueueHandle<DispatchState>;
type Formats = Mutex<Vec<String>>;

pub(crate) struct Drops {
    manager: Option<WlDataDeviceManager>,
    devices: HashMap<WlSeat, WlDataDevice>,
    drag: HashMap<WlDataDevice, Drag>,
}
struct Drag {
    offer: WlDataOffer,
    window: Weak<Window>,
    mime: Option<&'static str>,
}
impl Drops {
    pub fn new(globals: &GlobalList, q: &Q) -> Self {
        Self { manager: globals.bind(q, 1..=3, ()).ok(), devices: HashMap::new(), drag: HashMap::new() }
    }
    pub fn bind(&mut self, q: &Q, seat: &WlSeat) {
        if let Some(manager) = &self.manager {
            self.devices.entry(seat.clone()).or_insert_with(|| manager.get_data_device(seat, q, ()));
        }
    }
    pub fn remove(&mut self, seat: &WlSeat) {
        if let Some(device) = self.devices.remove(seat) {
            self.end(&device, false);
            if device.version() >= 2 {
                device.release();
            }
        }
    }
    fn end(&mut self, device: &WlDataDevice, dropped: bool) {
        let Some(Drag { offer, window, mime }) = self.drag.remove(device) else { return };
        if let Some(w) = window.upgrade() {
            w.send(Event::DropHover(false));
            if let (true, Some(mime)) = (dropped, mime) {
                let input = w.drop_input.borrow().clone();
                crate::mainloop::spawn(async move {
                    let result = glib::future_with_timeout(Duration::from_secs(2), read(&offer, mime)).await;
                    if let Ok(Some(item)) = result {
                        if with_input(&input, |h| h.drop_spotify(item)).unwrap_or(false) && offer.version() >= 3 {
                            offer.finish();
                        }
                    }
                    offer.destroy();
                    crate::runtime::client().flush();
                });
                return;
            }
        }
        offer.destroy();
    }
}

wayland_client::delegate_noop!(DispatchState: ignore WlDataDeviceManager);
impl Dispatch<WlDataOffer, Formats> for DispatchState {
    fn event(_: &mut Self, _: &WlDataOffer, event: wl_data_offer::Event, formats: &Formats, _: &Connection, _: &Q) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            formats.lock().unwrap().push(mime_type);
        }
    }
}
impl Dispatch<WlDataDevice, ()> for DispatchState {
    wayland_client::event_created_child!(DispatchState, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Formats::default())
    ]);
    fn event(state: &mut Self, device: &WlDataDevice, event: wl_data_device::Event, _: &(), _: &Connection, _: &Q) {
        use wl_data_device::Event as Data;
        match event {
            Data::Enter { serial, surface, id: Some(offer), .. } => {
                let window = state.client.window(&surface);
                let mime = window.as_ref().and_then(|w| {
                    let input = w.drop_input.borrow().clone();
                    if !with_input(&input, |h| h.accepts_spotify_drops()).unwrap_or(false) {
                        return None;
                    }
                    let formats = offer.data::<Formats>()?.lock().ok()?;
                    FORMATS.iter().copied().find(|m| formats.iter().any(|f| f == m))
                });
                offer.accept(serial, mime.map(str::to_owned));
                if mime.is_some() {
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::Copy, DndAction::Copy);
                    }
                    if let Some(w) = &window {
                        w.send(Event::DropHover(true));
                    }
                }
                state
                    .drops
                    .drag
                    .insert(device.clone(), Drag { offer, window: window.as_ref().map(Rc::downgrade).unwrap_or_default(), mime });
            }
            Data::Leave => state.drops.end(device, false),
            Data::Drop => state.drops.end(device, true),
            Data::Selection { id: Some(offer) } => offer.destroy(),
            _ => {}
        }
    }
}

async fn read(offer: &WlDataOffer, mime: &str) -> Option<SpotifyDrop> {
    let (reader, writer) = std::io::pipe().ok()?;
    offer.receive(mime.to_owned(), writer.as_fd());
    drop(writer);
    crate::runtime::client().flush();
    let pipe = async_io::Async::new(reader).ok()?;
    let mut buf = [0; LIMIT + 1];
    let mut n = 0;
    while n < buf.len() {
        let got = pipe.read_with(|mut r| r.read(&mut buf[n..])).await.ok()?;
        if got == 0 {
            break;
        }
        n += got;
    }
    decode(mime, &buf[..n])
}

fn decode(mime: &str, bytes: &[u8]) -> Option<SpotifyDrop> {
    if bytes.len() > LIMIT {
        return None;
    }
    if mime == "text/x-moz-url" {
        // Chromium and Firefox send the URL, a newline and the link title in UTF-16.
        let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) {
            let units = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
            String::from_utf16(&units.collect::<Vec<_>>()).ok()?
        } else {
            std::str::from_utf8(bytes).ok()?.to_owned()
        };
        return SpotifyDrop::parse(text.trim_start_matches('\u{feff}').lines().next()?.trim_end_matches('\0'));
    }
    SpotifyDrop::parse(std::str::from_utf8(bytes).ok()?.trim_end_matches('\0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_drag_formats() {
        let url = "https://open.spotify.com/track/46ksjcxTeB1jAjCFZDSKDK?autoplay_ok=1";
        let moz = format!("{url}\nSpotify track").encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        for item in [
            decode("text/x-moz-url", &moz),
            decode("text/uri-list", format!("# link\r\n{url}\r\n").as_bytes()),
            decode("text/plain;charset=utf-8", url.as_bytes()),
        ] {
            assert_eq!(item.unwrap().resolve().unwrap(), "spotify:track:46ksjcxTeB1jAjCFZDSKDK");
        }
        assert!(decode("text/plain", b"5mk7W7T94UaUBMCJb9T5Dp").is_some());
        assert!(decode("text/x-moz-url", b"https://example.org/\n5mk7W7T94UaUBMCJb9T5Dp").is_none());
        assert!(decode("text/plain", &[b'a'; LIMIT + 1]).is_none());
    }
}
