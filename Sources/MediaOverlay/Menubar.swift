import AppKit
import SwiftUI

/// The record, shrunk into the menu bar: the cover keeps spinning, and a pencil ring breathes with the music.
struct MenubarIcon: View {
    static let disc: Double = 16
    static let width: CGFloat = 28

    @ObservedObject var m: Model
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let D = MenubarIcon.disc
        let ink = scheme == .dark ? Color.white : Color.black
        let level = Double(m.analyzer.level), bass = Double(m.analyzer.bass)
        ZStack {
            // A loose loop around the record, only while there is sound.
            Circle()
                .trim(from: 0.04, to: 0.97)
                .stroke(ink.opacity(0.85), style: StrokeStyle(lineWidth: 0.7 + 0.9 * level, lineCap: .round))
                .frame(width: D + 3 + 3 * level, height: D + 2 + 3 * level)
                .rotationEffect(.radians(-m.t * 0.9))
                .opacity(smoothstep(0.02, 0.12, level))

            ZStack {
                CoverArt(info: m.info)
                Circle().strokeBorder(ink.opacity(0.3), lineWidth: 0.5)
            }
            .frame(width: D, height: D)
            .clipShape(Circle())
            .rotationEffect(.radians(m.discAngle))
            .mask(Ring(inner: 0.24).fill(style: FillStyle(eoFill: true)))
            .scaleEffect(1 + 0.05 * bass)
        }
        .frame(width: MenubarIcon.width, height: 22)
        .opacity(m.menubarIconOpacity)
    }
}

/// SwiftUI drawing inside the status button that lets every click through to the button.
private final class PassthroughHostingView<V: View>: NSHostingView<V> {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

/// The menu bar half of the app: a status item that shows the record and drops it down when clicked.
final class MenubarItem: NSObject {
    private let item: NSStatusItem
    var onClick: (() -> Void)?
    var onRightClick: (() -> NSMenu)?

    init(model: Model) {
        item = NSStatusBar.system.statusItem(withLength: MenubarIcon.width)
        super.init()
        guard let button = item.button else { return }
        let host = PassthroughHostingView(rootView: MenubarIcon(m: model))
        host.frame = button.bounds
        host.autoresizingMask = [.width, .height]
        button.addSubview(host)
        button.setAccessibilityLabel("Media Overlay")
        button.target = self
        button.action = #selector(clicked)
        button.sendAction(on: [.leftMouseUp, .rightMouseUp])
    }

    deinit { NSStatusBar.system.removeStatusItem(item) }

    /// Centre of the icon in screen coordinates.
    var anchor: CGPoint? {
        guard let w = item.button?.window else { return nil }
        return CGPoint(x: w.frame.midX, y: w.frame.midY)
    }

    var isHighlighted: Bool {
        get { item.button?.isHighlighted ?? false }
        set { item.button?.highlight(newValue) }
    }

    @objc private func clicked() {
        let e = NSApp.currentEvent
        if e?.type == .rightMouseUp || e?.modifierFlags.contains(.control) == true, let menu = onRightClick?() {
            item.menu = menu
            item.button?.performClick(nil)
            item.menu = nil
        } else {
            onClick?()
        }
    }
}
