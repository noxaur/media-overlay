//! Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.

use super::{DreamState, DreamStyle};

/// The kept dream pressings, in the order overlay-gpu makes their pipelines.
pub static STYLES: &[DreamStyle] = &[
    DreamStyle { id: "badge", name: "Badge", dream: "Letterpress", transition: 1, spin: -0.30, state: "restart" },
    DreamStyle { id: "band", name: "Band", dream: "Motion blur", transition: 1, spin: -2.40, state: "nooutput" },
    DreamStyle { id: "bubble", name: "Bubble", dream: "Liquid glass", transition: 2, spin: -0.30, state: "idle" },
    DreamStyle { id: "testpress", name: "Test pressing", dream: "Wet ink", transition: 9, spin: -0.20, state: "bridge" },
    DreamStyle { id: "tape", name: "Caution tape", dream: "In the wind", transition: 0, spin: -0.15, state: "platform" },
    DreamStyle { id: "glitch", name: "Glitch", dream: "Datamosh", transition: 14, spin: -0.30, state: "unknown" },
    DreamStyle { id: "riso", name: "Riso", dream: "Live misregistration", transition: 11, spin: -0.25, state: "gone" },
    DreamStyle { id: "signage", name: "Road sign", dream: "Retroreflective", transition: 6, spin: -0.12, state: "bridge" },
    DreamStyle { id: "unbounded", name: "Wide", dream: "Droste", transition: 8, spin: -0.20, state: "platform" },
    DreamStyle { id: "flexi", name: "Flexi disc", dream: "Backlit flex", transition: 2, spin: -0.25, state: "nocover" },
    DreamStyle { id: "sketch", name: "Sketch", dream: "Line boil", transition: 12, spin: -0.10, state: "tap" },
    DreamStyle { id: "ringmorph", name: "Colour band", dream: "Molten band", transition: 2, spin: -0.30, state: "deaf" },
    DreamStyle { id: "terminal", name: "Terminal", dream: "ASCII tube", transition: 9, spin: -0.30, state: "bridge" },
    DreamStyle { id: "bignum", name: "Big number", dream: "Deep cut", transition: 6, spin: -0.25, state: "restart" },
    DreamStyle { id: "typeset", name: "Picture disc", dream: "Under thick acrylic", transition: 1, spin: -0.30, state: "gone" },
    DreamStyle { id: "splatter", name: "Splatter", dream: "Impasto", transition: 0, spin: -0.15, state: "unknown" },
    DreamStyle { id: "bauhaus", name: "Bauhaus", dream: "Light-space modulator", transition: 6, spin: -0.10, state: "nooutput" },
    DreamStyle { id: "ticket", name: "Ticket", dream: "Security foil", transition: 6, spin: -0.15, state: "platform" },
    DreamStyle { id: "patch", name: "Patch", dream: "Embroidered", transition: 0, spin: -0.10, state: "deaf" },
    DreamStyle { id: "obi", name: "Obi strip", dream: "Hot foil", transition: 9, spin: -0.15, state: "bridge" },
    DreamStyle { id: "stickers", name: "Sticker bomb", dream: "Lifted stickers", transition: 0, spin: -0.15, state: "gone" },
];

/// Every state a record can show: playing, then each error in turn.
pub static STATES: &[DreamState] = &[
    DreamState { id: "playing", code: "▶", title: "NOW PLAYING", accent: [1.000, 0.824, 0.239] },
    DreamState { id: "idle", code: "00", title: "NOTHING PLAYING", accent: [0.624, 0.827, 1.000] },
    DreamState { id: "nocover", code: "01", title: "NO COVER", accent: [0.624, 0.827, 1.000] },
    DreamState { id: "bridge", code: "02", title: "NO BRIDGE", accent: [1.000, 0.294, 0.169] },
    DreamState { id: "restart", code: "03", title: "RECONNECTING", accent: [1.000, 0.698, 0.118] },
    DreamState { id: "deaf", code: "04", title: "CAN'T HEAR", accent: [1.000, 0.698, 0.118] },
    DreamState { id: "tap", code: "05", title: "TAP FAILED", accent: [1.000, 0.698, 0.118] },
    DreamState { id: "nooutput", code: "06", title: "NO OUTPUT", accent: [1.000, 0.698, 0.118] },
    DreamState { id: "novolume", code: "07", title: "NO VOLUME", accent: [0.624, 0.827, 1.000] },
    DreamState { id: "gone", code: "08", title: "PLAYER GONE", accent: [1.000, 0.698, 0.118] },
    DreamState { id: "playerctl", code: "09", title: "NO PLAYERCTL", accent: [1.000, 0.294, 0.169] },
    DreamState { id: "platform", code: "10", title: "NO ADAPTER", accent: [1.000, 0.294, 0.169] },
    DreamState { id: "unknown", code: "??", title: "SOMETHING SKIPPED", accent: [0.784, 1.000, 0.180] },
];

/// A style's WebPs (`assets/records`, made by raster.mjs), one per entry of `STATES`, in that order.
macro_rules! webps {
    ($style:literal) => {
        [
        include_bytes!(concat!("../../../../../assets/records/", $style, "/playing.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/idle.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/nocover.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/bridge.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/restart.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/deaf.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/tap.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/nooutput.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/novolume.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/gone.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/playerctl.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/platform.webp")),
        include_bytes!(concat!("../../../../../assets/records/", $style, "/unknown.webp")),
        ]
    };
}

static RECORDS: &[(&str, [&[u8]; 13])] = &[
    ("badge", webps!("badge")),
    ("band", webps!("band")),
    ("bubble", webps!("bubble")),
    ("testpress", webps!("testpress")),
    ("tape", webps!("tape")),
    ("glitch", webps!("glitch")),
    ("riso", webps!("riso")),
    ("signage", webps!("signage")),
    ("unbounded", webps!("unbounded")),
    ("flexi", webps!("flexi")),
    ("sketch", webps!("sketch")),
    ("ringmorph", webps!("ringmorph")),
    ("terminal", webps!("terminal")),
    ("bignum", webps!("bignum")),
    ("typeset", webps!("typeset")),
    ("splatter", webps!("splatter")),
    ("bauhaus", webps!("bauhaus")),
    ("ticket", webps!("ticket")),
    ("patch", webps!("patch")),
    ("obi", webps!("obi")),
    ("stickers", webps!("stickers")),
];

/// A style's record in a state, as WebP.
pub(super) fn raster(style: &str, state: &str) -> Option<&'static [u8]> {
    let (_, files) = RECORDS.iter().find(|(id, _)| *id == style)?;
    Some(files[STATES.iter().position(|s| s.id == state)?])
}
