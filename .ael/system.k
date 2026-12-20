import ael
import ael.impl
import ael.ref

ael.Component("app") {
    consumes = [ref.interface("platform")]
    title = "Media Overlay"
    statement = "Selects the host adapter and wires playback, scenes and rendering into the executable."
    uses = [
        ael.Use(ref.component("appkit")) { purpose = "Initialize the macOS application." }
        ael.Use(ref.component("core")) { purpose = "Construct the player controller." }
        ael.Use(ref.component("draw")) { purpose = "Select scenes for rendering." }
        ael.Use(ref.component("gpu")) { purpose = "Initialize GPU resources." }
        ael.Use(ref.component("linux")) { purpose = "Launch the Linux host." }
        ael.Use(ref.component("mac")) { purpose = "Launch the macOS host." }
    ]
}
impl.Bind(ref.component("app")) { owns = [impl.glob("crates/media-overlay/**")] }

ael.Component("core") {
    consumes = [ref.interface("platform")]
    title = "Playback and interaction"
    statement = "Owns player state, input, docking and audio analysis behind portable platform traits."
    forbids = [
        ael.Forbid(ref.component("gtk")) { reason = "Keep widget toolkits out of portable code." }
        ael.Forbid(ref.component("appkit")) { reason = "Keep macOS windows in the native adapter." }
        ael.Forbid(ref.component("wayland")) { reason = "Keep surface negotiation in the Linux adapter." }
        ael.Forbid(ref.component("vulkan")) { reason = "Only the GPU renderer submits Vulkan work." }
        ael.Forbid(ref.component("app")) { reason = "Only the executable wires the layers together." }
        ael.Forbid(ref.component("mac")) { reason = "Keep native integration behind platform traits." }
        ael.Forbid(ref.component("linux")) { reason = "Keep native integration behind platform traits." }
        ael.Forbid(ref.component("draw")) { reason = "Player state must be usable without scene drawing." }
        ael.Forbid(ref.component("text")) { reason = "Font shaping belongs behind the drawing interface." }
        ael.Forbid(ref.component("gpu")) { reason = "The renderer implements portable contracts without exposing Vulkan to them." }
    ]
}
impl.Bind(ref.component("core")) { owns = [impl.glob("crates/overlay-core/**")] }

ael.Component("draw") {
    consumes = [ref.interface("drawing")]
    title = "Scene drawing"
    statement = "Draws each scene once against the Canvas and Compositor traits."
    uses = [
        ael.Use(ref.component("core")) { purpose = "Read scene state and geometry." }
    ]
    forbids = [
        ael.Forbid(ref.component("gtk")) { reason = "Keep widget toolkits out of portable code." }
        ael.Forbid(ref.component("appkit")) { reason = "Keep macOS windows in the native adapter." }
        ael.Forbid(ref.component("wayland")) { reason = "Keep surface negotiation in the Linux adapter." }
        ael.Forbid(ref.component("vulkan")) { reason = "Only the GPU renderer submits Vulkan work." }
        ael.Forbid(ref.component("app")) { reason = "Only the executable wires the layers together." }
        ael.Forbid(ref.component("mac")) { reason = "Keep native integration behind platform traits." }
        ael.Forbid(ref.component("linux")) { reason = "Keep native integration behind platform traits." }
        ael.Forbid(ref.component("text")) { reason = "Font shaping belongs behind the drawing interface." }
        ael.Forbid(ref.component("gpu")) { reason = "The renderer implements portable contracts without exposing Vulkan to them." }
    ]
}
impl.Bind(ref.component("draw")) { owns = [impl.glob("crates/overlay-draw/**")] }

ael.Component("gpu") {
    implements = [ref.interface("drawing")]
    title = "Vulkan renderer"
    statement = "Implements the shared drawing contracts on Vulkan, including MoltenVK on macOS."
    uses = [
        ael.Use(ref.component("vulkan")) { purpose = "Submit device work." }
        ael.Use(ref.component("core")) { purpose = "Transform shared geometry." }
        ael.Use(ref.component("draw")) { purpose = "Implement Canvas and Compositor." }
        ael.Use(ref.component("text")) { purpose = "Obtain shaped glyphs." }
    ]
    forbids = [
        ael.Forbid(ref.component("app")) { reason = "Only the executable wires the layers together." }
        ael.Forbid(ref.component("mac")) { reason = "Keep native integration behind platform traits." }
        ael.Forbid(ref.component("linux")) { reason = "Keep native integration behind platform traits." }
    ]
}
impl.Bind(ref.component("gpu")) { owns = [impl.glob("crates/overlay-gpu/**")] }

ael.Component("text") {
    title = "Text layout"
    statement = "Shapes text and supplies font outlines for the renderer to fill."
    uses = [
        ael.Use(ref.component("appkit")) { purpose = "Compare font metrics in macOS parity tests." }
        ael.Use(ref.component("core")) { purpose = "Position glyphs in shared coordinates." }
        ael.Use(ref.component("draw")) { purpose = "Interpret scene font and text requests." }
    ]
    forbids = [
        ael.Forbid(ref.component("app")) { reason = "Only the executable wires the layers together." }
        ael.Forbid(ref.component("mac")) { reason = "Keep native integration behind platform traits." }
        ael.Forbid(ref.component("linux")) { reason = "Keep native integration behind platform traits." }
        ael.Forbid(ref.component("gpu")) { reason = "The renderer implements portable contracts without exposing Vulkan to them." }
    ]
}
impl.Bind(ref.component("text")) { owns = [impl.glob("crates/overlay-text/**")] }

ael.Component("linux") {
    implements = [ref.interface("platform")]
    title = "Linux adapter"
    statement = "Connects Wayland surfaces, MPRIS and monitor audio to the shared player."
    uses = [
        ael.Use(ref.component("wayland")) { purpose = "Negotiate surfaces and deliver frames." }
        ael.Use(ref.component("core")) { purpose = "Implement platform services and dispatch input." }
        ael.Use(ref.component("draw")) { purpose = "Compose player scenes for native surfaces." }
        ael.Use(ref.component("gpu")) { purpose = "Present rendered frames to the window system." }
    ]
    forbids = [
        ael.Forbid(ref.component("app")) { reason = "Only the executable wires the layers together." }
        ael.Forbid(ref.component("mac")) { reason = "Each host must build independently." }
    ]
}
impl.Bind(ref.component("linux")) { owns = [impl.glob("crates/overlay-linux/**")] }

ael.Component("mac") {
    implements = [ref.interface("platform"), ref.interface("media_remote")]
    title = "macOS adapter"
    statement = "Connects native windows, audio and the MediaRemote helper process to the shared player."
    uses = [
        ael.Use(ref.component("appkit")) { purpose = "Manage native windows." }
        ael.Use(ref.component("core")) { purpose = "Implement platform services and dispatch input." }
        ael.Use(ref.component("draw")) { purpose = "Compose player scenes for native surfaces." }
        ael.Use(ref.component("gpu")) { purpose = "Present rendered frames to the window system." }
    ]
    forbids = [
        ael.Forbid(ref.component("app")) { reason = "Only the executable wires the layers together." }
        ael.Forbid(ref.component("linux")) { reason = "Each host must build independently." }
    ]
}
impl.Bind(ref.component("mac")) {
    owns = [impl.glob("crates/overlay-mac/**"), impl.glob("crates/mediaremote-bridge/**")]
}

ael.Component("tools") {
    title = "Development tools"
    statement = "Produces scene assets, bundles and performance measurements outside the player."
}
impl.Bind(ref.component("tools")) { owns = [impl.glob("scripts/**")] }
