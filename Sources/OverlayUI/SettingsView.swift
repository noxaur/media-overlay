#if canImport(SwiftUI)
import OverlayCore
import PlatformInterface
import SwiftUI

/// Lets SwiftUI watch the core's flags.
public final class FlagsObserver: ObservableObject {
    public let flags: FeatureFlags
    private var token: AnyObject?

    public init(_ flags: FeatureFlags) {
        self.flags = flags
        token = flags.observe { [weak self] in self?.objectWillChange.send() }
    }
}

/// The settings window: feature flags, drawn by hand. Flags that work everywhere come first,
/// then the ones for this platform, then the ones for other platforms, greyed out.
public struct SettingsView: View {
    @ObservedObject var store: FlagsObserver
    @Environment(\.colorScheme) private var scheme

    public init(flags: FlagsObserver) { store = flags }

    public static let width: CGFloat = 340

    public var body: some View {
        let ink = Sketch.Palette.of(scheme)
        let flags = store.flags
        let here = flags.available
        let agnostic = here.filter(\.isPlatformAgnostic)
        let native = here.filter { !$0.isPlatformAgnostic }
        let elsewhere = flags.elsewhere

        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Feature flags")
                    .font(Sketch.font(26))
                    .foregroundStyle(ink.ink)
                Underline(seed: 3)
                    .fill(ink.marker)
                    .frame(width: 128, height: 4)
            }
            .padding(.bottom, 20)

            if !agnostic.isEmpty { section("Everywhere", agnostic, seed: 11, enabled: true) }
            if !native.isEmpty { section(flags.platform.name, native, seed: 23, enabled: true) }
            if !elsewhere.isEmpty {
                let names = Set(elsewhere.flatMap(\.platforms)).subtracting([flags.platform])
                let label = PlatformKind.allCases.filter(names.contains).map(\.name).joined(separator: " and ")
                section("Only on \(label)", elsewhere, seed: 37, enabled: false)
            }

            HStack {
                Spacer()
                SketchButton(title: "Reset all", seed: 5) { flags.resetAll() }
                    .disabled(!flags.anyChanged)
            }
        }
        .padding(.horizontal, 20)
        .padding(.top, 34)       // clear of the traffic lights
        .padding(.bottom, 16)
        .frame(width: Self.width, alignment: .leading)
        .background(ink.paper)
        .environment(\.palette, ink)
    }

    private func section(_ title: String, _ list: [FeatureFlag], seed: UInt64, enabled: Bool) -> some View {
        let ink = Sketch.Palette.of(scheme)
        return VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(Sketch.font(15))
                .foregroundStyle(ink.faint)
                .padding(.leading, 4)
            VStack(spacing: 0) {
                ForEach(Array(list.enumerated()), id: \.element.id) { i, f in
                    let flags = store.flags
                    FlagRow(flag: f, flags: flags, seed: seed &+ UInt64(i) &* 13, enabled: enabled,
                            on: enabled ? flags.isOn(f) : f.defaultValue, changed: enabled && flags.isChanged(f),
                            locked: flags.isLocked(f))
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 4)
            .background(SketchBox(radius: 14, seed: seed, wobble: 1.3, passes: 1).stroke(ink.ink.opacity(enabled ? 0.45 : 0.2), style: .init(lineWidth: 1.2, lineCap: .round, lineJoin: .round)))
        }
        .padding(.bottom, 18)
    }
}

private struct FlagRow: View {
    let flag: FeatureFlag
    let flags: FeatureFlags
    let seed: UInt64
    let enabled: Bool
    // Passed in as values so SwiftUI sees the row change; `flags` itself isn't observable.
    let on: Bool
    let changed: Bool
    let locked: Bool
    @Environment(\.palette) private var ink

    var body: some View {
        HStack(spacing: 6) {
            Text(flag.title)
                .font(Sketch.font(18))
                .foregroundStyle(ink.ink)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
                .onTapGesture { if enabled && !locked { flags.toggle(flag) } }
                .accessibilityHidden(true)

            if changed {
                Button { flags.reset(flag) } label: {
                    ResetGlyph()
                        .stroke(ink.faint, style: .init(lineWidth: 1.5, lineCap: .round, lineJoin: .round))
                        .frame(width: 13, height: 13)
                        .frame(width: 32, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(Pressable())
                .help("Back to \(flag.defaultValue ? "on" : "off")")
                .accessibilityLabel("Reset \(flag.title)")
                .transition(.opacity.combined(with: .scale(scale: 0.6)))
            }

            SketchToggle(isOn: on, seed: seed) { flags.toggle(flag) }
                .disabled(!enabled || locked)
                .help(locked ? "Set by MO_FLAG_\(flag.id) for this run" : "")
                .accessibilityLabel(flag.title)
        }
        .frame(height: 46)
        .opacity(enabled ? 1 : 0.4)
        .help(enabled ? "" : "Only on \(flag.platformLabel)")
        .animation(.easeOut(duration: 0.18), value: changed)
    }
}

/// A switch drawn in pen: an outlined pill that gets coloured in with marker when on,
/// and a little record for a knob that rolls across.
struct SketchToggle: View {
    let isOn: Bool
    let seed: UInt64
    let action: () -> Void
    @Environment(\.palette) private var ink
    @Environment(\.isEnabled) private var isEnabled

    private let w: CGFloat = 48, h: CGFloat = 28
    private var knob: CGFloat { h - 8 }
    private var travel: CGFloat { w - knob - 8 }

    var body: some View {
        Button(action: action) {
            ZStack(alignment: .leading) {
                Hatch(seed: seed)
                    .trim(from: 0, to: isOn ? 1 : 0)
                    .stroke(ink.marker, style: .init(lineWidth: 2.1, lineCap: .round, lineJoin: .round))
                    .padding(2.5)
                    .clipShape(Capsule().inset(by: 2.5))
                    .animation(.easeOut(duration: isOn ? 0.38 : 0.2), value: isOn)

                // Redrawn whenever it flips, like crossing out and drawing it again.
                SketchBox(radius: h / 2, seed: seed &+ (isOn ? 1 : 0), wobble: 0.8)
                    .stroke(ink.ink.opacity(isOn ? 1 : 0.7), style: .init(lineWidth: 1.4, lineCap: .round, lineJoin: .round))

                Record(on: isOn)
                    .frame(width: knob, height: knob)
                    .rotationEffect(.radians(isOn ? Double(travel / (knob / 2)) : 0))
                    .offset(x: 4 + (isOn ? travel : 0))
                    .animation(.spring(response: 0.34, dampingFraction: 0.72), value: isOn)
            }
            .frame(width: w, height: h)
            .frame(width: w + 4, height: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(Pressable())
        .accessibilityValue(isOn ? "On" : "Off")
        .accessibilityAddTraits(.isToggle)
    }

    private struct Record: View {
        let on: Bool
        @Environment(\.palette) private var ink

        var body: some View {
            ZStack {
                Circle().fill(ink.ink)
                Circle().stroke(ink.paper.opacity(0.18), lineWidth: 0.7).padding(3.5)
                Circle().fill(on ? ink.marker : ink.paper.opacity(0.85)).padding(6.2)
                // A mark on the label, so you can see it roll.
                Capsule().fill(ink.ink.opacity(0.8)).frame(width: 1.2, height: 3).offset(y: -2.6)
                Circle().fill(ink.ink).frame(width: 1.6, height: 1.6)
            }
        }
    }
}

/// A pen-drawn button: a word in a wobbly box.
struct SketchButton: View {
    let title: String
    let seed: UInt64
    let action: () -> Void
    @Environment(\.palette) private var ink
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(Sketch.font(16))
                .foregroundStyle(ink.ink)
                .padding(.horizontal, 14)
                .frame(height: 32)
                .background(SketchBox(radius: 9, seed: seed, wobble: 0.9)
                    .stroke(ink.ink, style: .init(lineWidth: 1.3, lineCap: .round, lineJoin: .round)))
                .frame(height: 44)
                .contentShape(Rectangle())
                .opacity(isEnabled ? 1 : 0.35)
        }
        .buttonStyle(Pressable())
    }
}

private struct Pressable: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.92 : 1)
            .animation(.spring(response: 0.2, dampingFraction: 0.65), value: configuration.isPressed)
    }
}

private struct PaletteKey: EnvironmentKey {
    static let defaultValue = Sketch.Palette.of(.light)
}

extension EnvironmentValues {
    var palette: Sketch.Palette {
        get { self[PaletteKey.self] }
        set { self[PaletteKey.self] = newValue }
    }
}
#endif
