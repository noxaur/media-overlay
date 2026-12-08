// swift-tools-version:6.0
import PackageDescription

// Layers, top to bottom (see README › Architecture):
//   OverlayUI          presentation: the floating record, tab and menu bar icon (SwiftUI)
//   OverlayCore        shared application core: playback, state, docking policy, audio analysis
//   PlatformInterface  platform abstraction: media, audio, windows, docking, capabilities
//   MacAdapter / LinuxAdapter   system integration, one per platform
// The MediaOverlay executable is the composition root that wires one adapter to the core and UI.

let swiftSettings: [SwiftSetting] = [.swiftLanguageMode(.v5)]

let package = Package(
    name: "MediaOverlay",
    platforms: [.macOS(.v15)],
    targets: [
        .target(name: "PlatformInterface", swiftSettings: swiftSettings),
        // Linux: GTK 4 (with Cairo, Pango and GIO) plus gtk4-layer-shell, which the module map links.
        .systemLibrary(name: "CGtk", pkgConfig: "gtk4",
                       providers: [.apt(["libgtk-4-dev", "libgtk4-layer-shell-dev"]), .yum(["gtk4-devel", "gtk4-layer-shell-devel"])]),
        // The StatusNotifierItem and dbusmenu D-Bus server for the tray icon, in C because GVariant is varargs.
        .target(name: "CLinuxShim", dependencies: [.target(name: "CGtk", condition: .when(platforms: [.linux]))]),
        .target(name: "OverlayCore", dependencies: ["PlatformInterface"], swiftSettings: swiftSettings),
        .target(name: "OverlayUI", dependencies: ["OverlayCore", "PlatformInterface"], exclude: ["Resources"], swiftSettings: swiftSettings),
        .target(name: "MacAdapter", dependencies: ["PlatformInterface"], swiftSettings: swiftSettings),
        .target(name: "LinuxAdapter", dependencies: [
            "PlatformInterface",
            .target(name: "CGtk", condition: .when(platforms: [.linux])),
            .target(name: "CLinuxShim", condition: .when(platforms: [.linux])),
        ], swiftSettings: swiftSettings),
        // Linux presentation: the record drawn with Cairo, the counterpart of OverlayUI.
        .target(name: "OverlayCairo", dependencies: [
            "OverlayCore", "PlatformInterface",
            .target(name: "CGtk", condition: .when(platforms: [.linux])),
        ], swiftSettings: swiftSettings),
        .executableTarget(
            name: "MediaOverlay",
            dependencies: [
                "OverlayCore",
                "PlatformInterface",
                .target(name: "OverlayUI", condition: .when(platforms: [.macOS])),
                .target(name: "MacAdapter", condition: .when(platforms: [.macOS])),
                .target(name: "LinuxAdapter", condition: .when(platforms: [.linux])),
                .target(name: "OverlayCairo", condition: .when(platforms: [.linux])),
            ],
            swiftSettings: swiftSettings + [.unsafeFlags(["-Ounchecked"], .when(configuration: .release))]
        ),
        .testTarget(name: "OverlayCoreTests", dependencies: ["OverlayCore", "PlatformInterface"]),
        .testTarget(name: "LinuxAdapterTests", dependencies: ["LinuxAdapter", "PlatformInterface"]),
    ]
)
