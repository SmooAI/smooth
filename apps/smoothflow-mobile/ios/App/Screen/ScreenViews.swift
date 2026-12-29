import SwiftUI
import UIKit

/// The Mac's screen, all over the phone's.
struct MacScreenView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State var screen: MacScreen
    @State private var isBarShown = true
    @State private var isTyping = false
    @State private var hasButtons = false
    @State private var isHelping = false
    @State private var held: Set<String> = []

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            switch screen.state {
            case .live: live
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
            if screen.state != .live {
                VStack {
                    HStack { round("xmark", "Close") { dismiss() }.accessibilityIdentifier("screen.close"); Spacer() }
                        .padding(.horizontal, FlowTheme.Space.md)
                        .padding(.top, FlowTheme.Space.xs)
                    Spacer()
                }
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
        .onChange(of: screen.state) { _, s in
            UIApplication.shared.isIdleTimerDisabled = s == .live
            if s != .live { (isTyping, isHelping, held) = (false, false, []) }
        }
        .sheet(isPresented: $isHelping) { ScreenHelp(screen: screen) }
        // Not for .inactive: Face ID itself makes the app that.
        .onChange(of: phase) { _, p in switch p {
            case .background: screen.left()
            case .active: screen.back()
            default: break
            }
        }
    }

    /// The picture ends where the bar begins, so nothing of the Mac hides behind it.
    private var live: some View {
        VStack(spacing: 0) {
            ScreenCanvas(screen: screen)
                .ignoresSafeArea(.container, edges: isBarShown || isTyping ? [.top, .horizontal] : .all)
                .accessibilityElement()
                .accessibilityLabel("Your Mac's screen")
                .accessibilityIdentifier("screen.canvas")
                .overlay(alignment: .bottomTrailing) {
                    if !isBarShown {
                        round("chevron.up", "Show the controls") { isBarShown = true }
                            .padding(FlowTheme.Space.md)
                            .accessibilityIdentifier("screen.show")
                    }
                }
            if let a = screen.agents {
                if let q = a.question { AgentQuestion(q: q) { screen.answer(q, $0) } } else if isBarShown || a.isHeld { AgentStrip(screen: screen, agents: a) }
            }
            if isTyping { keys }
            if isBarShown {
                if hasButtons { buttons }
                bar
            }
        }
        .background { KeyCatcher(isOn: $isTyping, onText: typed, onDelete: { key("delete") }).frame(width: 1, height: 1).accessibilityHidden(true) }
    }

    private var bar: some View {
        HStack(spacing: 0) {
            if screen.isUsable {
                tool("keyboard", "Keyboard", isOn: isTyping) { isTyping.toggle() }.accessibilityIdentifier("screen.keyboard")
                tool("computermouse", "Mouse buttons", isOn: hasButtons) { hasButtons.toggle() }.accessibilityIdentifier("screen.mouse")
            } else {
                tool(screen.follows ? "cursorarrow.motionlines" : "cursorarrow", "Follow the pointer", isOn: screen.follows) { screen.follows.toggle() }
                    .accessibilityIdentifier("screen.follow")
            }
            tool(screen.seesAll ? "arrow.up.left.and.arrow.down.right" : "arrow.down.right.and.arrow.up.left", screen.seesAll ? "Larger" : "Show all of it", isOn: false) { screen.zoomOut(!screen.seesAll) }
                .accessibilityIdentifier("screen.fit")
            if screen.displays.count > 1 {
                Menu {
                    ForEach(screen.displays) { d in
                        Button { screen.follows = false; screen.choose(d) } label: {
                            if d.id == screen.display?.id { Label(d.name, systemImage: "checkmark") } else { Text(d.name) }
                        }
                    }
                } label: { mark("display.2", isOn: false) }
                .accessibilityLabel("Choose a display")
                .accessibilityIdentifier("screen.displays")
            }
            tool("questionmark", "Help", isOn: false) { isHelping = true }.accessibilityIdentifier("screen.help")
            tool("chevron.down", "Hide the controls", isOn: false) { (isBarShown, isTyping) = (false, false) }.accessibilityIdentifier("screen.hide")
            tool("xmark", "Close", isOn: false) { dismiss() }.accessibilityIdentifier("screen.close")
        }
        .background(Color.black)
        .overlay(alignment: .top) { Rectangle().fill(.white.opacity(0.18)).frame(height: 1) }
    }

    private var buttons: some View {
        HStack(spacing: FlowTheme.Space.sm) {
            ForEach([(ScreenTalk.Button.left, "Left"), (.middle, "Middle"), (.right, "Right")], id: \.0) { b, name in
                Button(name) {}
                    .buttonStyle(HeldStyle { screen.press(b, isDown: $0) })
                    .accessibilityLabel("\(name) mouse button")
                    .accessibilityIdentifier("screen.button.\(b.rawValue)")
                    .accessibilityAction { screen.click(b) }
            }
        }
        .padding(.horizontal, FlowTheme.Space.md)
        .padding(.vertical, FlowTheme.Space.xs)
        .background(Color.black)
    }

    // MARK: typing

    private var keys: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: FlowTheme.Space.xs) {
                ForEach([("cmd", "⌘", "Command"), ("shift", "⇧", "Shift"), ("alt", "⌥", "Option"), ("ctrl", "⌃", "Control")], id: \.0) { id, sign, name in
                    cap(sign, name, isOn: held.contains(id)) { held.formSymmetricDifference([id]) }
                }
                ForEach([("escape", "esc", "Escape"), ("tab", "tab", "Tab"), ("left", "←", "Left"), ("down", "↓", "Down"), ("up", "↑", "Up"), ("right", "→", "Right"), ("space", "space", "Space"),
                         ("home", "home", "Home"), ("end", "end", "End"), ("pageup", "page up", "Page up"), ("pagedown", "page down", "Page down"), ("forwarddelete", "del", "Delete forward")], id: \.0) { id, sign, name in
                    cap(sign, name, isOn: false) { key(id) }.accessibilityIdentifier("screen.key.\(id)")
                }
            }
            .padding(.horizontal, FlowTheme.Space.sm)
        }
        .padding(.vertical, FlowTheme.Space.xs)
        .background(Color.black)
    }

    private func cap(_ sign: String, _ name: String, isOn: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(sign)
                .font(.callout.weight(.medium))
                .foregroundStyle(isOn ? .black : .white)
                .padding(.horizontal, FlowTheme.Space.sm)
                .frame(minWidth: FlowTheme.touchTarget, minHeight: FlowTheme.touchTarget)
                .background(isOn ? .white : .white.opacity(0.16), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(name)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    /// With ⌘ and the like it is a shortcut, once.
    private func key(_ name: String) {
        screen.key((["ctrl", "alt", "shift", "cmd"].filter(held.contains) + [name]).joined(separator: "+"))
        held = []
    }

    private func typed(_ s: String) {
        if s == "\n" { return key("return") }
        guard !held.isEmpty, s.count == 1 else { return screen.type(s) }
        if held == ["shift"] { held = []; return screen.type(s.uppercased()) }
        if s != s.lowercased() { held.insert("shift") }
        key(s == " " ? "space" : s.lowercased())
    }

    private func tool(_ image: String, _ label: String, isOn: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) { mark(image, isOn: isOn) }
            .buttonStyle(.plain)
            .accessibilityLabel(label)
            .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private func mark(_ image: String, isOn: Bool) -> some View {
        Image(systemName: image)
            .font(.title3)
            .symbolVariant(isOn ? .fill : .none)
            .foregroundStyle(.white.opacity(isOn ? 1 : 0.8))
            .frame(maxWidth: .infinity, minHeight: 52)
            .background { if isOn { RoundedRectangle(cornerRadius: 10, style: .continuous).fill(.white.opacity(0.18)).padding(4) } }
            .contentShape(Rectangle())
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

/// Down as long as the finger is, so that another one can drag meanwhile.
private struct HeldStyle: ButtonStyle {
    let onPress: (Bool) -> Void
    func makeBody(configuration c: Configuration) -> some View {
        c.label
            .font(.callout.weight(.medium))
            .foregroundStyle(c.isPressed ? .black : .white)
            .frame(maxWidth: .infinity, minHeight: FlowTheme.touchTarget)
            .background(c.isPressed ? .white : .white.opacity(0.16), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            .onChange(of: c.isPressed) { _, isDown in onPress(isDown) }
    }
}

private struct ScreenHelp: View {
    let screen: MacScreen

    var body: some View {
        NavigationStack {
            List {
                if screen.agents?.work != nil || screen.agents?.isHeld == true {
                    Section("Agents") {
                        row("eye", "Watch", "Shows the agent's own window, also when others cover it. You only look.")
                        row("hand.raised", "Take over", "The agent waits and you use the Mac. Hand it back when you are done. If this phone is away for ten minutes, the agent is stopped.")
                        row("stop", "Stop", "Ends what the agent is doing. It has to ask you again.")
                    }
                }
                if screen.isWatching {
                    Section("Looking") {
                        row("hand.draw", "Drag", "Moves the picture.")
                        row("arrow.up.left.and.arrow.down.right", "Pinch", "Makes it larger or smaller.")
                        row("hand.tap", "Tap twice", "Reading size there, and back.")
                    }
                } else if screen.isUsable {
                    Section("Your fingers") {
                        row("hand.draw", "Drag", "Moves the pointer. It stays in the middle and the screen goes past.")
                        row("hand.tap", "Tap", "Clicks where the pointer is. Twice for a double click.")
                        row("cursorarrow.and.square.on.square.dashed", "Hold, then drag", "Drags and drops, or selects text.")
                        row("cursorarrow.click.2", "Tap with two fingers", "Right click.")
                        row("arrow.up.and.down", "Drag with two fingers", "Scrolls.")
                        row("arrow.up.left.and.arrow.down.right", "Pinch", "Makes it larger or smaller.")
                    }
                    Section("The bar") {
                        row("arrow.down.right.and.arrow.up.left", "Show all", "Everything at once, and back to reading size.")
                        row("keyboard", "Keyboard", "Types on your Mac. Tap ⌘, ⌥, ⌃ or ⇧ first for a shortcut.")
                        row("computermouse", "Mouse buttons", "Hold one while another finger drags.")
                        if screen.displays.count > 1 { row("display.2", "Displays", "All together, or one of them.") }
                    }
                } else {
                    Section {
                        Text(screen.display?.takesInput == nil ? "Update SmoothFlow on your Mac to control it from here." : "To control your Mac from here, open SmoothFlow there, Settings, Permissions, and switch on “Use Mac apps”. Then connect again.")
                    }
                    Section("Looking") {
                        row("hand.draw", "Drag", "Moves the picture.")
                        row("arrow.up.left.and.arrow.down.right", "Pinch", "Makes it larger or smaller.")
                        row("hand.tap", "Tap twice", "Shows all of it.")
                    }
                }
                if let d = screen.display {
                    Section("What you see") { LabeledContent(d.name, value: "\(Int(d.size.width)) × \(Int(d.size.height))") }
                }
            }
            .navigationTitle("Your Mac's screen")
            .navigationBarTitleDisplayMode(.inline)
        }
        .presentationDetents([.medium, .large])
        .accessibilityIdentifier("screen.helpsheet")
    }

    private func row(_ image: String, _ title: String, _ text: String) -> some View {
        Label {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                Text(text).font(.footnote).foregroundStyle(.secondary)
            }
        } icon: { Image(systemName: image) }
            .accessibilityElement(children: .combine)
    }
}

/// Brings up the keyboard without a field: what is typed goes to the Mac as it is.
private struct KeyCatcher: UIViewRepresentable {
    @Binding var isOn: Bool
    let onText: (String) -> Void
    let onDelete: () -> Void

    func makeUIView(context _: Context) -> Catcher { Catcher() }

    func updateUIView(_ v: Catcher, context _: Context) {
        (v.onText, v.onDelete, v.onEnd) = (onText, onDelete, { isOn = false })
        guard isOn != v.isFirstResponder else { return }
        // Not during SwiftUI's update.
        Task { @MainActor in _ = isOn ? v.becomeFirstResponder() : v.resignFirstResponder() }
    }

    final class Catcher: UIView, UIKeyInput {
        var onText: (String) -> Void = { _ in }, onDelete: () -> Void = {}, onEnd: () -> Void = {}
        // Nothing here may be learned or corrected: it can be a password.
        var autocorrectionType: UITextAutocorrectionType = .no
        var autocapitalizationType: UITextAutocapitalizationType = .none
        var spellCheckingType: UITextSpellCheckingType = .no
        var smartQuotesType: UITextSmartQuotesType = .no
        var smartDashesType: UITextSmartDashesType = .no
        var smartInsertDeleteType: UITextSmartInsertDeleteType = .no
        var keyboardAppearance: UIKeyboardAppearance = .dark
        override var canBecomeFirstResponder: Bool { true }
        // Otherwise the delete key does nothing.
        var hasText: Bool { true }
        func insertText(_ s: String) { onText(s) }
        func deleteBackward() { onDelete() }
        override func resignFirstResponder() -> Bool {
            defer { onEnd() }
            return super.resignFirstResponder()
        }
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
    /// Two fingers either scroll or zoom, whichever they start with.
    private enum Two { case none, scroll, zoom }
    private var two = Two.none
    /// Only for looking: when clicking, two taps are two clicks.
    private let twice = UITapGestureRecognizer()
    private var holdAt: CGPoint?
    /// When fingers last dragged or pinched. iOS takes a short pinch for a tap too.
    private var movedAt: Double = 0
    private var isStill: Bool { CACurrentMediaTime() - movedAt > 0.12 }
    private let bump = UIImpactFeedbackGenerator(style: .medium)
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
        pan.maximumNumberOfTouches = 1
        let two = UIPanGestureRecognizer(target: self, action: #selector(draggedByTwo))
        (two.minimumNumberOfTouches, two.maximumNumberOfTouches) = (2, 2)
        let tap = UITapGestureRecognizer(target: self, action: #selector(tapped)), right = UITapGestureRecognizer(target: self, action: #selector(tappedByTwo))
        right.numberOfTouchesRequired = 2
        twice.addTarget(self, action: #selector(tappedTwice))
        twice.numberOfTapsRequired = 2
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(heldDown))
        hold.minimumPressDuration = 0.4
        for g in [pan, two, pinch, tap, right, twice, hold] { g.delegate = self; addGestureRecognizer(g) }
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
        let d = g.translation(in: self), v = g.velocity(in: self)
        g.setTranslation(.zero, in: self)
        // The hold moves it already.
        guard d != .zero, holdAt == nil else { return }
        movedAt = CACurrentMediaTime()
        if screen.isUsable { return screen.move(by: CGSize(width: d.x, height: d.y), speed: hypot(v.x, v.y)) }
        screen.follows = false
        screen.window?.drag(by: CGSize(width: d.x, height: d.y))
    }

    @objc private func draggedByTwo(_ g: UIPanGestureRecognizer) {
        let d = g.translation(in: self)
        if g.state == .ended || g.state == .cancelled {
            let v = g.velocity(in: self)
            if two == .scroll, g.state == .ended { screen.fling(CGSize(width: v.x, height: v.y)) }
            if !isPinching { two = .none }
            return
        }
        if !screen.isUsable {
            g.setTranslation(.zero, in: self)
            screen.window?.drag(by: CGSize(width: d.x, height: d.y))
            return
        }
        if two == .none, hypot(d.x, d.y) > 8 { two = .scroll }
        guard two == .scroll else { return }
        movedAt = CACurrentMediaTime()
        g.setTranslation(.zero, in: self)
        screen.scroll(by: CGSize(width: d.x, height: d.y))
    }

    @objc private func pinched(_ g: UIPinchGestureRecognizer) {
        if g.state == .began { zoomBefore = screen.window?.zoom ?? 1 }
        isPinching = g.state == .began || g.state == .changed
        defer { if !isPinching { two = .none } }
        guard screen.isUsable else { screen.window?.pinch(to: zoomBefore * g.scale, around: g.location(in: self)); return }
        if two == .none, abs(g.scale - 1) > 0.06 { two = .zoom }
        guard two == .zoom, let w = screen.window else { return }
        movedAt = CACurrentMediaTime()
        // Around the pointer, which stays in the middle.
        screen.window?.pinch(to: zoomBefore * g.scale, around: screen.pointer.map(w.inView) ?? g.location(in: self))
    }

    @objc private func tapped() { if screen.isUsable, isStill { screen.click() } }
    @objc private func tappedByTwo() { if screen.isUsable, isStill { screen.click(.right) } }

    /// The button stays down until the finger leaves: drag and drop, or selecting.
    @objc private func heldDown(_ g: UILongPressGestureRecognizer) {
        guard screen.isUsable else { return }
        let p = g.location(in: self)
        switch g.state {
        case .began:
            holdAt = p
            bump.impactOccurred()
            screen.press(.left, isDown: true)
        case .changed:
            guard let from = holdAt else { return }
            holdAt = p
            screen.move(by: CGSize(width: p.x - from.x, height: p.y - from.y), speed: 0)
        default:
            guard holdAt != nil else { return }
            holdAt = nil
            screen.press(.left, isDown: false)
        }
    }

    /// All of it, and back to reading size there.
    @objc private func tappedTwice(_ g: UITapGestureRecognizer) {
        guard !screen.isUsable, let w = screen.window else { return }
        screen.window?.pinch(to: w.zoom > w.whole * 1.05 ? w.whole : max(1, w.whole * 2), around: g.location(in: self))
    }

    func gestureRecognizer(_: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith _: UIGestureRecognizer) -> Bool { true }
}
