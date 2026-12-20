import ael
import ael.impl
import ael.ref

ael.Component("gtk") {
    title = "GTK widgets"
    statement = "The former GTK host used these bindings before the move to native Wayland."
    external = True
}

impl.Bind(ref.component("gtk")) {
    packages = ["gtk4", "gtk4_layer_shell"]
}

ael.Component("appkit") {
    title = "AppKit windows"
    statement = "AppKit provides macOS application, window and font APIs."
    external = True
}

impl.Bind(ref.component("appkit")) {
    packages = ["objc2_app_kit"]
}

ael.Component("vulkan") {
    title = "Vulkan bindings"
    statement = "The renderer uses ash to manage Vulkan devices, resources and submissions."
    external = True
}

impl.Bind(ref.component("vulkan")) {
    packages = ["ash"]
}

ael.Component("wayland") {
    title = "Wayland client APIs"
    statement = "The Linux host uses Wayland protocols and Smithay to manage surfaces and input."
    external = True
}
impl.Bind(ref.component("wayland")) {
    packages = ["wayland_client", "wayland_protocols", "smithay_client_toolkit"]
}
