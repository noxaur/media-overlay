#if canImport(SwiftUI)
import OverlayCore
import PlatformInterface
import SwiftUI

/// The record, shrunk into the menu bar: the cover keeps spinning, and a pencil ring breathes with the music.
public struct MenubarIcon: View {
    @ObservedObject var m: Model

    public init(m: Model) { self.m = m }
    @Environment(\.colorScheme) private var scheme

    public var body: some View {
        let D = Metrics.menubarDisc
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
        .frame(width: Metrics.menubarItemWidth, height: 22)
        .opacity(m.menubarIconOpacity)
    }
}
#endif
