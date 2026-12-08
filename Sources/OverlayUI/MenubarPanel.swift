#if canImport(SwiftUI)
import OverlayCore
import PlatformInterface
import SwiftUI

/// The dropdown under the menu bar icon. The record floats in its own window over the top of this card,
/// so the card leaves room for it and then lists the track, a seek bar and the transport.
/// One margin (`Metrics.panelMargin`) runs around everything, including the record.
public struct MenubarPanel: View {
    @ObservedObject var m: Model
    let menu: () -> [MenuEntry]

    @State private var scrub: Double?

    public init(m: Model, menu: @escaping () -> [MenuEntry]) {
        self.m = m
        self.menu = menu
    }

    private let pad = Metrics.panelMargin

    public var body: some View {
        let deck = m.deck
        let hasTrack = deck.media.hasTrack

        VStack(spacing: 0) {
            // Where the record hangs.
            Color.clear.frame(height: Metrics.discDiameter)
                .padding(.top, Metrics.panelDiscInset)

            VStack(spacing: 2) {
                Text(hasTrack ? m.info.title : "Nothing playing")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(hasTrack ? .primary : .secondary)
                if hasTrack, let line = subtitle(deck) {
                    Text(line)
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                }
            }
            .lineLimit(1)
            .truncationMode(.tail)
            .frame(maxWidth: .infinity)
            .frame(height: 36)
            .padding(.top, pad)

            seekBar(deck: deck)
                .padding(.top, 12)
                .opacity(hasTrack ? 1 : 0.4)
                .allowsHitTesting(hasTrack)

            HStack(spacing: 0) {
                moreMenu
                Spacer(minLength: 0)
                Group {
                    transport("backward.fill", size: 15) { deck.previous() }
                    transport(deck.isPlaying ? "pause.fill" : "play.fill", size: 22) { deck.togglePlay() }
                        .contentTransition(.symbolEffect(.replace))
                    transport("forward.fill", size: 15) { deck.next() }
                }
                .disabled(!hasTrack)
                Spacer(minLength: 0)
                openApp(deck)
            }
            .padding(.top, 4)
        }
        .padding(.horizontal, pad)
        .padding(.bottom, pad - 6)   // the buttons' own touch area makes up the rest
        .frame(width: Metrics.panelWidth, height: Metrics.panelHeight, alignment: .top)
    }

    private func subtitle(_ deck: Deck) -> String? {
        let artist = m.info.artist
        return artist.isEmpty ? deck.media.appName : artist
    }

    // MARK: seek bar

    private func seekBar(deck: Deck) -> some View {
        let duration = deck.duration
        let position = scrub ?? deck.position
        let fraction = duration > 0 ? min(1, max(0, position / duration)) : 0
        let active = scrub != nil

        return VStack(spacing: 4) {
            GeometryReader { geo in
                let w = geo.size.width
                ZStack(alignment: .leading) {
                    Capsule().fill(.primary.opacity(0.12))
                    Capsule().fill(.primary.opacity(active ? 0.9 : 0.7))
                        .frame(width: max(5, w * fraction))
                }
                .frame(height: active ? 7 : 5)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .onChanged { g in
                            guard duration > 0 else { return }
                            scrub = min(1, max(0, g.location.x / w)) * duration
                        }
                        .onEnded { _ in
                            if let t = scrub { deck.seek(to: t) }
                            scrub = nil
                        }
                )
                .animation(.easeOut(duration: 0.12), value: active)
            }
            .frame(height: 14)

            HStack {
                Text(clock(position))
                Spacer()
                Text(duration > 0 ? "-" + clock(max(0, duration - position)) : "")
            }
            .font(.system(size: 10, weight: .medium).monospacedDigit())
            .foregroundStyle(.secondary)
        }
    }

    // MARK: controls

    private func transport(_ symbol: String, size: CGFloat, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: size, weight: .medium))
                .frame(width: 48, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(Press(ink: .primary))
    }

    /// Bring the player forward; the record already shows what it is.
    @ViewBuilder private func openApp(_ deck: Deck) -> some View {
        if let app = deck.media.appName {
            Button { deck.media.showApp() } label: { corner("arrow.up.forward.app") }
                .buttonStyle(Press(ink: .secondary))
                .help("Open \(app)")
        } else {
            corner("arrow.up.forward.app").hidden()
        }
    }

    private var moreMenu: some View {
        Menu {
            ForEach(Array(menu().enumerated()), id: \.offset) { _, entry in
                switch entry.kind {
                case .separator: Divider()
                case .label: Text(entry.title)
                case .action(let run):
                    Button(action: run) {
                        if entry.checked { Label(entry.title, systemImage: "checkmark") } else { Text(entry.title) }
                    }
                }
            }
        } label: {
            corner("ellipsis")
        }
        .menuStyle(.button)
        .buttonStyle(Press(ink: .secondary))
        .menuIndicator(.hidden)
        .fixedSize()
    }

    private func corner(_ symbol: String) -> some View {
        Image(systemName: symbol)
            .font(.system(size: 13, weight: .medium))
            .frame(width: 32, height: 44)
            .contentShape(Rectangle())
    }
}

private struct Press: ButtonStyle {
    let ink: HierarchicalShapeStyle
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .foregroundStyle(ink)
            .opacity(configuration.isPressed ? 0.5 : 1)
            .scaleEffect(configuration.isPressed ? 0.88 : 1)
            .animation(.spring(response: 0.2, dampingFraction: 0.65), value: configuration.isPressed)
    }
}
#endif
