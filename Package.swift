// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "MediaOverlay",
    platforms: [.macOS(.v15)],
    targets: [
        .executableTarget(
            name: "MediaOverlay",
            path: "Sources/MediaOverlay",
            swiftSettings: [.swiftLanguageMode(.v5), .unsafeFlags(["-Ounchecked"], .when(configuration: .release))]
        )
    ]
)
