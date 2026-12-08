import Foundation
import PlatformInterface

/// A switch for a piece of the app. Declare one as a static below and add it to `all`.
/// `platforms` limits it to some operating systems; leave it empty for a flag that works everywhere.
public struct FeatureFlag: Identifiable, Hashable {
    public let id: String
    public let title: String
    public let platforms: Set<PlatformKind>
    public let defaultValue: Bool

    public init(_ id: String, title: String, platforms: Set<PlatformKind> = [], default defaultValue: Bool) {
        self.id = id
        self.title = title
        self.platforms = platforms
        self.defaultValue = defaultValue
    }

    public var isPlatformAgnostic: Bool { platforms.isEmpty }
    public func runs(on kind: PlatformKind) -> Bool { platforms.isEmpty || platforms.contains(kind) }

    /// "Everywhere", "macOS", "Linux", or "macOS and Linux".
    public var platformLabel: String {
        if platforms.isEmpty { return "Everywhere" }
        return PlatformKind.allCases.filter(platforms.contains).map(\.name).joined(separator: " and ")
    }
}

extension FeatureFlag {
    /// The pen loops around the record that move with the music.
    public static let scribble = FeatureFlag("scribble", title: "Scribble halo", default: true)
    /// Two-finger scroll over the record winds the song.
    public static let scrollToWind = FeatureFlag("scrollToWind", title: "Scroll to wind", default: true)
    /// The record opens into a card under the menu bar instead of hanging there bare.
    public static let menubarCard = FeatureFlag("menubarCard", title: "Menu bar card", platforms: [.macOS], default: true)
    /// Liquid Glass behind the menu bar card (macOS 26+); off draws the older frosted popover.
    public static let liquidGlass = FeatureFlag("liquidGlass", title: "Liquid Glass", platforms: [.macOS], default: true)
    /// A runtime Hyprland layer rule so the compositor doesn't animate the overlay as it moves.
    public static let hyprlandRules = FeatureFlag("hyprlandRules", title: "Still overlay on Hyprland", platforms: [.linux], default: true)

    /// The record as vinyl on a wall-mounted teak turntable, instead of a CD. Drawn by the macOS presentation only.
    public static let vinyl = FeatureFlag("vinyl", title: "Vinyl turntable", platforms: [.macOS], default: true)
    /// The cover printed across the whole vinyl, not just its label.
    public static let pictureDisc = FeatureFlag("pictureDisc", title: "Picture disc", platforms: [.macOS], default: false)

    public static let all: [FeatureFlag] = [.scribble, .scrollToWind, .vinyl, .pictureDisc, .menubarCard, .liquidGlass, .hyprlandRules]
}

/// Reads and writes flags through the platform's preferences. A flag that doesn't run on this
/// platform is always off here, whatever is stored.
public final class FeatureFlags {
    public let platform: PlatformKind
    public let flags: [FeatureFlag]
    private let store: PreferenceStore
    private var observers: [UUID: () -> Void] = [:]
    /// Set from the environment for one run, never saved: `MO_FLAG_scribble=0`.
    private let overrides: [String: Bool]

    public init(store: PreferenceStore, platform: PlatformKind = .current, flags: [FeatureFlag] = FeatureFlag.all,
                environment: [String: String] = ProcessInfo.processInfo.environment) {
        self.store = store
        self.platform = platform
        self.flags = flags
        var overrides: [String: Bool] = [:]
        for f in flags {
            if let raw = environment["MO_FLAG_\(f.id)"] {
                overrides[f.id] = ["1", "true", "on", "yes"].contains(raw.lowercased())
            }
        }
        self.overrides = overrides
    }

    static func key(_ f: FeatureFlag) -> String { "flag.\(f.id)" }

    /// The flags that run here, agnostic ones first.
    public var available: [FeatureFlag] { sorted(flags.filter { $0.runs(on: platform) }) }
    /// Flags that only run on other platforms.
    public var elsewhere: [FeatureFlag] { flags.filter { !$0.runs(on: platform) } }

    private func sorted(_ list: [FeatureFlag]) -> [FeatureFlag] {
        list.filter(\.isPlatformAgnostic) + list.filter { !$0.isPlatformAgnostic }
    }

    public func isOn(_ f: FeatureFlag) -> Bool {
        guard f.runs(on: platform) else { return false }
        return overrides[f.id] ?? store.value(Self.key(f)) ?? f.defaultValue
    }

    /// Set from the environment for this run; it can't be changed until the app restarts without it.
    public func isLocked(_ f: FeatureFlag) -> Bool { overrides[f.id] != nil }

    /// Whether someone changed it from its default in settings.
    public func isChanged(_ f: FeatureFlag) -> Bool {
        f.runs(on: platform) && !isLocked(f) && store.value(Self.key(f)).map { $0 != f.defaultValue } ?? false
    }

    public func set(_ f: FeatureFlag, _ on: Bool) {
        guard f.runs(on: platform), !isLocked(f), on != isOn(f) else { return }
        store.set(on == f.defaultValue ? nil : on, for: Self.key(f))
        notify()
    }

    public func toggle(_ f: FeatureFlag) { set(f, !isOn(f)) }

    public func reset(_ f: FeatureFlag) {
        guard isChanged(f) else { return }
        store.set(nil, for: Self.key(f))
        notify()
    }

    public var anyChanged: Bool { available.contains(where: isChanged) }

    public func resetAll() {
        let changed = available.filter(isChanged)
        guard !changed.isEmpty else { return }
        for f in changed { store.set(nil, for: Self.key(f)) }
        notify()
    }

    /// Calls `handler` after every change until the returned token is released.
    public func observe(_ handler: @escaping () -> Void) -> AnyObject {
        let id = UUID()
        observers[id] = handler
        return Token { [weak self] in self?.observers[id] = nil }
    }

    private func notify() { for h in observers.values { h() } }

    private final class Token {
        let cancel: () -> Void
        init(_ cancel: @escaping () -> Void) { self.cancel = cancel }
        deinit { cancel() }
    }
}
