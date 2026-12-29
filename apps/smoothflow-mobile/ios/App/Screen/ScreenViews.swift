import SwiftUI
import UIKit

/// The Mac's screen, all over the phone's.
struct MacScreenView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State var screen: MacScreen

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            switch screen.state {
            case .live:
                ScreenCanvas(screen: screen).ignoresSafeArea()
                    .accessibilityElement()
                    .accessibilityLabel("Your Mac's screen")
                    .accessibilityIdentifier("screen.canvas")
            case .connecting: note { AuroraSpinner(); text("Connecting to your Mac…") }
            case let .compare(digits):
                note {
                    text("Allow this on your Mac")
                    Text(digits)
                        .font(.system(size: 44, weight: .semibold, design: .monospaced))
                        .accessibilityIdentifier("screen.digits")
                    text("Only if it shows the same number. You can leave this app to do it: your Mac asks for five minutes. Next time it takes just \(ChipKey.name).")
                }
            case let .ended(why):
                note {
                    text(why).accessibilityIdentifier("screen.ended")
                    Button("Connect again") { screen.open() }
                        .font(.body.weight(.semibold))
                        .padding(.horizontal, FlowTheme.Space.lg)
                        .frame(minHeight: FlowTheme.touchTarget)
                        .background(FlowTheme.coral, in: Capsule())
                        .accessibilityIdentifier("screen.again")
                }
            }
            VStack {
                controls
                Spacer()
            }
        }
        .foregroundStyle(.white)
        .statusBarHidden()
        .persistentSystemOverlays(.hidden)
        .task { screen.open() }
        .onDisappear {
            screen.close()
            UIApplication.shared.isIdleTimerDisabled = false
        }
        .onChange(of: screen.state) { _, s in UIApplication.shared.isIdleTimerDisabled = s == .live }
        // Not for .inactive: Face ID itself makes the app that.
        .onChange(of: phase) { _, p in switch p {
            case .background: screen.left()
            case .active: screen.back()
            default: break
            }
        }
    }

    private var controls: some View {
        HStack(spacing: FlowTheme.Space.sm) {
            round("xmark", "Close") { dismiss() }.accessibilityIdentifier("screen.close")
            Spacer()
            if screen.state == .live {
                if screen.displays.count > 1 {
                    Menu {
                        ForEach(screen.displays) { d in
                            Button { screen.follows = false; screen.choose(d) } label: {
                                if d.id == screen.display?.id { Label(d.name, systemImage: "checkmark") } else { Text(d.name) }
                            }
                        }
                    } label: { badge("display.2") }
                    .accessibilityLabel("Choose a display")
                    .accessibilityIdentifier("screen.displays")
                }
                round(screen.follows ? "cursorarrow.motionlines" : "cursorarrow", "Follow the pointer") { screen.follows.toggle() }
                    .accessibilityAddTraits(screen.follows ? .isSelected : [])
                    .accessibilityIdentifier("screen.follow")
            }
        }
        .padding(.horizontal, FlowTheme.Space.md)
        .padding(.top, FlowTheme.Space.xs)
    }

    private func round(_ image: String, _ label: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) { badge(image) }.buttonStyle(.plain).accessibilityLabel(label)
    }

    private func badge(_ image: String) -> some View {
        Image(systemName: image)
            .font(.body.weight(.semibold))
            .foregroundStyle(.white)
            .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
            .background(.black.opacity(0.55), in: Circle())
            .overlay(Circle().strokeBorder(.white.opacity(0.18), lineWidth: 1))
    }

    private func text(_ s: String) -> Text { Text(s).font(FlowTheme.TextStyle.callout) }

    private func note(@ViewBuilder _ inside: () -> some View) -> some View {
        VStack(spacing: FlowTheme.Space.lg, content: inside)
            .multilineTextAlignment(.center)
            .padding(FlowTheme.Space.xl)
            .frame(maxWidth: 420)
    }
}

private struct ScreenCanvas: UIViewRepresentable {
    let screen: MacScreen
    func makeUIView(context _: Context) -> CanvasView { CanvasView(screen) }
    func updateUIView(_: CanvasView, context _: Context) {}
    static func dismantleUIView(_ v: CanvasView, coordinator _: ()) { v.end() }
}

/// Draws the last picture where it belongs, which needn't be all that is in view: moving
/// shows at once and the Mac fills in the rest.
final class CanvasView: UIView, UIGestureRecognizerDelegate {
    private let screen: MacScreen
    private let picture = CALayer(), arrow = CAShapeLayer()
    private var shown: CGRect?, display: UInt32?
    private var link: CADisplayLink?
    private var isPinching = false
    private var zoomBefore: CGFloat = 1

    init(_ screen: MacScreen) {
        self.screen = screen
        super.init(frame: .zero)
        backgroundColor = .black
        clipsToBounds = true
        let p = CGMutablePath()
        p.addLines(between: [(0, 0), (0, 17), (4, 13.2), (6.6, 19.2), (9.2, 18.1), (6.7, 12.3), (12, 12.3)].map { CGPoint(x: $0.0, y: $0.1) })
        p.closeSubpath()
        (arrow.path, arrow.fillColor, arrow.strokeColor, arrow.lineWidth, arrow.lineJoin, arrow.isHidden) = (p, UIColor.black.cgColor, UIColor.white.cgColor, 1.5, .round, true)
        layer.addSublayer(picture)
        layer.addSublayer(arrow)
        let pan = UIPanGestureRecognizer(target: self, action: #selector(dragged)), pinch = UIPinchGestureRecognizer(target: self, action: #selector(pinched))
        let twice = UITapGestureRecognizer(target: self, action: #selector(tapped))
        twice.numberOfTapsRequired = 2
        for g in [pan, pinch, twice] { g.delegate = self; addGestureRecognizer(g) }
        screen.onPicture = { [weak self] in self?.show($0) }
        let l = CADisplayLink(target: Ticker(self), selector: #selector(Ticker.tick))
        l.preferredFrameRateRange = .init(minimum: 30, maximum: 120, preferred: 120)
        l.add(to: .main, forMode: .common)
        link = l
    }

    @available(*, unavailable) required init?(coder _: NSCoder) { fatalError() }

    /// A display link holds on to its target.
    private final class Ticker {
        weak var view: CanvasView?
        init(_ v: CanvasView) { view = v }
        @MainActor @objc func tick(_ l: CADisplayLink) { view?.tick(l) }
    }

    func end() {
        link?.invalidate()
        link = nil
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        screen.resized(to: bounds.size)
    }

    private func show(_ s: ScreenDecoder.Shown) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        picture.contents = CVPixelBufferGetIOSurface(s.pixels)?.takeUnretainedValue()
        (shown, display) = (s.rect, s.display)
        place()
        CATransaction.commit()
    }

    private func tick(_ l: CADisplayLink) {
        screen.resized(to: bounds.size)
        screen.tick(seconds: l.targetTimestamp - l.timestamp, now: l.timestamp, scale: traitCollection.displayScale, isPinching: isPinching)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        place()
        CATransaction.commit()
    }

    private func place() {
        guard let w = screen.window else { return }
        // Another display's picture has no place on this one.
        picture.isHidden = display != screen.display?.id
        if let shown { picture.frame = CGRect(origin: w.inView(shown.origin), size: CGSize(width: shown.width * w.zoom, height: shown.height * w.zoom)) }
        arrow.isHidden = screen.pointer == nil
        if let p = screen.pointer { arrow.position = w.inView(p) }
    }

    @objc private func dragged(_ g: UIPanGestureRecognizer) {
        let d = g.translation(in: self)
        g.setTranslation(.zero, in: self)
        guard d != .zero else { return }
        // With two fingers it is part of the pinch.
        if g.numberOfTouches < 2, screen.follows { screen.follows = false }
        screen.window?.drag(by: CGSize(width: d.x, height: d.y))
    }

    @objc private func pinched(_ g: UIPinchGestureRecognizer) {
        if g.state == .began { zoomBefore = screen.window?.zoom ?? 1 }
        isPinching = g.state == .began || g.state == .changed
        screen.window?.pinch(to: zoomBefore * g.scale, around: g.location(in: self))
    }

    /// All of it, and back to reading size there.
    @objc private func tapped(_ g: UITapGestureRecognizer) {
        guard let w = screen.window else { return }
        screen.window?.pinch(to: w.zoom > w.whole * 1.05 ? w.whole : max(1, w.whole * 2), around: g.location(in: self))
    }

    func gestureRecognizer(_: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith _: UIGestureRecognizer) -> Bool { true }
}
