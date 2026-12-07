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
        .target(name: "OverlayCore", dependencies: ["PlatformInterface"], swiftSettings: swiftSettings),
        .target(name: "OverlayUI", dependencies: ["OverlayCore", "PlatformInterface"], swiftSettings: swiftSettings),
        .target(name: "MacAdapter", dependencies: ["PlatformInterface"], swiftSettings: swiftSettings),
        .target(name: "LinuxAdapter", dependencies: ["PlatformInterface"], swiftSettings: swiftSettings),
        .executableTarget(
            name: "MediaOverlay",
            dependencies: [
                "OverlayCore",
                "PlatformInterface",
                .target(name: "OverlayUI", condition: .when(platforms: [.macOS])),
                .target(name: "MacAdapter", condition: .when(platforms: [.macOS])),
                .target(name: "LinuxAdapter", condition: .when(platforms: [.linux])),
            ],
            swiftSettings: swiftSettings + [.unsafeFlags(["-Ounchecked"], .when(configuration: .release))]
        ),
        .testTarget(name: "OverlayCoreTests", dependencies: ["OverlayCore", "PlatformInterface"]),
        .testTarget(name: "LinuxAdapterTests", dependencies: ["LinuxAdapter", "PlatformInterface"]),
    ]
)
