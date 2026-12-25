import SwiftUI

// SMOODEV-4102: the one Smoo loading spinner on iOS, the Aurora "orbital comet"
// from packages/ui/components/loading-spinner.tsx drawn natively in SwiftUI.
//
// A thin ring (the orbital-ring avatar motif) with a comet arc riding it: the
// tail fades in teal, warms through gold and lands on a coral head. Small
// spinners (buttons, inline rows) draw in the foreground style instead, so they
// sit quietly on any button; the spectrum is spent only where a loader stands
// on its own.
//
// - Sized by the environment's `controlSize`, like `ProgressView`, so
//   `AuroraSpinner().controlSize(.small)` drops in for the system spinner.
// - Reduce Motion: the comet is replaced by a still, beaded ring that breathes
//   in opacity: activity without rotation.
// - VoiceOver reads one element, "Loading" by default.
//
// Use `AuroraSpinner` for a bare spinner and `AuroraLoadingState` for a spinner
// over a caption (the old `ProgressView("Loading…")`). The guard
// `pnpm lint:spinners` fails on a raw indeterminate `ProgressView`.

public enum AuroraSpinnerTone: Sendable {
    /// Teal → gold → coral comet. The default from `AuroraSpinnerSpec.auroraMinDiameter` up.
    case aurora
    /// The current foreground style. The default below it.
    case current
}

/// The spinner's geometry and timing, shared with the web and Android spinners.
public enum AuroraSpinnerSpec {
    /// From this diameter (points) a spinner reads as a standalone loader and carries the spectrum.
    public static let auroraMinDiameter: CGFloat = 20
    /// One comet revolution.
    public static let rotationPeriod: TimeInterval = 1
    /// One Reduce Motion breath: full opacity, down to `pulseMinOpacity`, back.
    public static let pulsePeriod: TimeInterval = 2
    public static let pulseMinOpacity = 0.5
    /// The faint track that keeps the ring legible on any ground.
    public static let trackOpacity = 0.15
    /// The Reduce Motion ring is cut into this many beads, each 20° of a 30° slot.
    public static let beadCount = 12
    public static let beadFill = 2.0 / 3.0
    /// The ring is 12% of the diameter thick, and never thinner than 2pt.
    public static let ringFraction: CGFloat = 0.12
    public static let minRingWidth: CGFloat = 2

    public static func defaultTone(diameter: CGFloat) -> AuroraSpinnerTone {
        diameter >= auroraMinDiameter ? .aurora : .current
    }

    public static func ringWidth(diameter: CGFloat) -> CGFloat {
        max(diameter * ringFraction, minRingWidth)
    }

    /// The comet's clockwise angle, in degrees, `elapsed` seconds in.
    public static func rotationDegrees(elapsed: TimeInterval) -> Double {
        let phase = elapsed.truncatingRemainder(dividingBy: rotationPeriod) / rotationPeriod
        return (phase < 0 ? phase + 1 : phase) * 360
    }

    /// The Reduce Motion ring's opacity, `elapsed` seconds in: 1 → 0.5 → 1 on a cosine.
    public static func pulseOpacity(elapsed: TimeInterval) -> Double {
        let phase = elapsed.truncatingRemainder(dividingBy: pulsePeriod) / pulsePeriod
        let wave = (1 + cos(2 * .pi * phase)) / 2
        return pulseMinOpacity + (1 - pulseMinOpacity) * wave
    }

    /// The diameter for a SwiftUI control size: `ProgressView`'s own scale.
    public static func diameter(for controlSize: ControlSize) -> CGFloat {
        switch controlSize {
        case .mini: 12
        case .small: 16
        case .regular: 20
        case .large: 32
        case .extraLarge: 40
        @unknown default: 20
        }
    }
}

public struct AuroraSpinner: View {
    private let diameter: CGFloat?
    private let tone: AuroraSpinnerTone?
    private let label: String

    @Environment(\.controlSize) private var controlSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// - Parameters:
    ///   - diameter: points; defaults by the environment's `controlSize`.
    ///   - tone: `.aurora` or `.current`; defaults by diameter.
    ///   - label: what VoiceOver reads.
    public init(diameter: CGFloat? = nil, tone: AuroraSpinnerTone? = nil, label: String = "Loading") {
        self.diameter = diameter
        self.tone = tone
        self.label = label
    }

    public var body: some View {
        let size = diameter ?? AuroraSpinnerSpec.diameter(for: controlSize)
        AuroraSpinnerGlyph(diameter: size, tone: tone ?? AuroraSpinnerSpec.defaultTone(diameter: size), reduceMotion: reduceMotion)
            .accessibilityElement()
            .accessibilityLabel(Text(label))
            .accessibilityAddTraits(.updatesFrequently)
    }
}

/// A centered loader for a section or screen: the aurora spinner over a quiet caption.
public struct AuroraLoadingState: View {
    private let label: String

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// - Parameter label: the visible caption, which is also what VoiceOver reads.
    public init(_ label: String = "Loading…") {
        self.label = label
    }

    public var body: some View {
        VStack(spacing: 12) {
            AuroraSpinnerGlyph(diameter: AuroraSpinnerSpec.diameter(for: .large), tone: .aurora, reduceMotion: reduceMotion)
            Text(label)
                .foregroundStyle(.secondary)
        }
        .accessibilityElement()
        .accessibilityLabel(Text(label))
        .accessibilityAddTraits(.updatesFrequently)
    }
}

/// The drawing alone. Every layer sits inside a fixed square, so swapping the
/// spinner in or out never shifts layout.
struct AuroraSpinnerGlyph: View {
    let diameter: CGFloat
    let tone: AuroraSpinnerTone
    let reduceMotion: Bool

    var body: some View {
        let width = AuroraSpinnerSpec.ringWidth(diameter: diameter)
        let ring = Circle().inset(by: width / 2)
        TimelineView(.animation) { context in
            let elapsed = context.date.timeIntervalSinceReferenceDate
            ZStack {
                ring.stroke(.foreground.opacity(AuroraSpinnerSpec.trackOpacity), lineWidth: width)
                if reduceMotion {
                    stillRing(ring, width: width)
                        .opacity(AuroraSpinnerSpec.pulseOpacity(elapsed: elapsed))
                } else {
                    comet(ring, width: width)
                        .rotationEffect(.degrees(AuroraSpinnerSpec.rotationDegrees(elapsed: elapsed)))
                }
            }
        }
        .frame(width: diameter, height: diameter)
        .accessibilityHidden(true)
    }

    /// Tail to head, clockwise from 12 o'clock; the head sits back at 12.
    private func comet(_ ring: some InsettableShape, width: CGFloat) -> some View {
        ZStack {
            switch tone {
            case .aurora:
                ring.stroke(
                    AngularGradient(stops: Self.auroraComet, center: .center, startAngle: .degrees(-90), endAngle: .degrees(270)),
                    lineWidth: width
                )
                Circle().fill(AuroraPalette.heat5).frame(width: width, height: width).offset(y: -(diameter - width) / 2)
            case .current:
                ring.stroke(.foreground, lineWidth: width)
                    .mask(ring.stroke(
                        AngularGradient(stops: Self.currentComet, center: .center, startAngle: .degrees(-90), endAngle: .degrees(270)),
                        lineWidth: width
                    ))
                Circle().fill(.foreground).frame(width: width, height: width).offset(y: -(diameter - width) / 2)
            }
        }
    }

    /// Reduce Motion: the ring cut into beads, so a still spinner still reads as working.
    private func stillRing(_ ring: some InsettableShape, width: CGFloat) -> some View {
        let slot = .pi * (diameter - width) / CGFloat(AuroraSpinnerSpec.beadCount)
        let style = StrokeStyle(lineWidth: width, dash: [slot * AuroraSpinnerSpec.beadFill, slot * (1 - AuroraSpinnerSpec.beadFill)])
        return Group {
            switch tone {
            case .aurora:
                ring.stroke(
                    AngularGradient(
                        colors: [AuroraPalette.heat0, AuroraPalette.heat3, AuroraPalette.heat5, AuroraPalette.heat0],
                        center: .center,
                        startAngle: .degrees(50),
                        endAngle: .degrees(410)
                    ),
                    style: style
                )
            case .current:
                ring.stroke(.foreground, style: style)
            }
        }
    }

    /// The web spinner's conic stops: clear for the first 70°, a teal tail, gold, a coral head.
    private static let auroraComet: [Gradient.Stop] = [
        .init(color: AuroraPalette.heat0.opacity(0), location: 0),
        .init(color: AuroraPalette.heat0.opacity(0), location: 70 / 360),
        .init(color: AuroraPalette.heat0.opacity(0.35), location: 130 / 360),
        .init(color: AuroraPalette.heat0, location: 200 / 360),
        .init(color: AuroraPalette.heat3, location: 290 / 360),
        .init(color: AuroraPalette.heat5, location: 1)
    ]

    /// The same comet as an opacity ramp over the foreground style.
    private static let currentComet: [Gradient.Stop] = [
        .init(color: .black.opacity(0), location: 0),
        .init(color: .black.opacity(0), location: 90 / 360),
        .init(color: .black.opacity(0.45), location: 180 / 360),
        .init(color: .black, location: 300 / 360),
        .init(color: .black, location: 1)
    ]
}

/// The three spectrum stops the spinner spends (packages/ui/globals.css heat-0/3/5).
enum AuroraPalette {
    static let heat0 = Color(red: 0, green: 166 / 255, blue: 166 / 255) // #00a6a6 teal
    static let heat3 = Color(red: 244 / 255, green: 159 / 255, blue: 10 / 255) // #f49f0a gold
    static let heat5 = Color(red: 1, green: 107 / 255, blue: 108 / 255) // #ff6b6c coral
}

#Preview("Aurora spinner") {
    HStack(spacing: 24) {
        AuroraSpinner().controlSize(.mini)
        AuroraSpinner().controlSize(.small)
        AuroraSpinner()
        AuroraSpinner().controlSize(.large)
        AuroraLoadingState()
    }
    .padding()
}
