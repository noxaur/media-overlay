//! Read browser links as text. GDK's file conversion can discard non-file URLs.
use gtk4::{gdk, prelude::*};
use overlay_core::spotify::SpotifyDrop;

pub const FORMATS: &[&str] = &["text/uri-list", "text/x-moz-url", "text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
const LIMIT: usize = 8192;

pub async fn read(drop: &gdk::Drop) -> Option<SpotifyDrop> {
    // Prefer the actual URL over any accompanying label or text selection.
    let formats = drop.formats();
    let mime = FORMATS.iter().copied().find(|mime| formats.contain_mime_type(mime))?;
    let (stream, _) = drop.read_future(&[mime], glib::Priority::DEFAULT).await.ok()?;
    let (buf, len, error) = stream.read_all_future(vec![0; LIMIT + 1], glib::Priority::DEFAULT).await.ok()?;
    if error.is_some() {
        return None;
    }
    decode(mime, &buf[..len])
}

fn decode(mime: &str, bytes: &[u8]) -> Option<SpotifyDrop> {
    if bytes.len() > LIMIT {
        return None;
    }
    if mime == "text/x-moz-url" {
        // Chromium and Firefox send the URL, a newline and the link title in UTF-16.
        let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) {
            let units = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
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
