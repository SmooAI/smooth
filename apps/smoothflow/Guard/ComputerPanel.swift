import AppKit
import Combine
import SwiftUI

/// A small panel over everything, top right (a phone's question in the middle, as the person looks up from it): the question whether an agent may use an
/// app or sign in somewhere, or a phone use this Mac, or who is using what, with Stop. It never takes the keyboard.
@MainActor
final class ComputerPanel {
    private let use: ComputerUse
    private let panel: NSPanel
    private var watching: AnyCancellable?

    init(use: ComputerUse, vault: VaultKeeper, screen: ScreenShare) {
        self.use = use
        panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = false
        panel.setAccessibilityIdentifier("computer.panel")
        let host = NSHostingView(rootView: ComputerPanelView(use: use, vault: vault, screen: screen))
        host.sizingOptions = [.intrinsicContentSize]
        panel.contentView = host
        let atWork = use.$work.combineLatest(use.$isHeld).map { $0 != nil || $1 }
        let agents = use.$question.combineLatest(atWork, vault.$question), phone = screen.$question.combineLatest(screen.$watcher)
        watching = agents.combineLatest(phone).receive(on: DispatchQueue.main).sink { [weak self] a, p in
            let isAsking = a.0 != nil || a.2 != nil || p.0 != nil
            self?.place(isShown: isAsking || a.1 || p.1 != nil, isAsking: isAsking, isPhone: p.0 != nil && a.2 == nil)
        }
    }

    private func place(isShown: Bool, isAsking: Bool, isPhone: Bool) {
        // The display with the pointer is the one in use.
        let pointed = isPhone ? NSScreen.screens.first { NSMouseInRect(NSEvent.mouseLocation, $0.frame, false) } : nil
        guard isShown, let screen = pointed ?? NSScreen.main, let host = panel.contentView else { return panel.orderOut(nil) }
        host.layoutSubtreeIfNeeded()
        let size = host.fittingSize, area = screen.visibleFrame
        let at = isPhone ? NSPoint(x: area.midX - size.width / 2, y: area.midY - size.height / 2) : NSPoint(x: area.maxX - size.width - 16, y: area.maxY - size.height - 16)
        panel.setFrame(NSRect(origin: at, size: size), display: true)
        let wasShown = panel.isVisible
        panel.orderFrontRegardless()
        if isAsking, !wasShown { NSSound(named: "Ping")?.play() }
    }
}

struct ComputerPanelView: View {
    @ObservedObject var use: ComputerUse
    @ObservedObject var vault: VaultKeeper
    @ObservedObject var screen: ScreenShare

    private var isAsking: Bool { use.question != nil || vault.question != nil || screen.question != nil }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        Group {
            if let q = vault.question { VaultQuestionView(keeper: vault, q: q).id(q.id) } else if let q = screen.question { phone(q) } else if let q = use.question { asking(q) } else {
                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                    if let name = screen.watcher { watched(name) }
                    if use.isHeld { held(use.work) } else if let w = use.work { working(w) }
                }
            }
        }
        .padding(Theme.Space.md)
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(isAsking ? Theme.amberBorder : Theme.borderStrong), lineWidth: 1))
        .fixedSize()
    }

    private func asking(_ q: ComputerUse.Question) -> some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            HStack(alignment: .top, spacing: Theme.Space.sm) {
                StateIndicator(kind: .ask, size: 14).padding(.top, 3)
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(q.agent) wants to use \(q.app)")
                        .font(Theme.TextStyle.cardTitle)
                        .foregroundStyle(Color(Theme.ink))
                    Text(q.isSensitive ? "It could read what is there and act as you. You'll be asked again in an hour." : "It could read what is there, click and type.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            HStack(spacing: Theme.Space.sm) {
                Button("Allow for an hour") { use.answer(.once, to: q.id) }.buttonStyle(PresencePrimaryButtonStyle())
                    .accessibilityIdentifier("computer.once")
                if !q.isSensitive {
                    Button("Until SmoothFlow quits") { use.answer(.always, to: q.id) }.buttonStyle(PresenceSecondaryButtonStyle())
                        .accessibilityIdentifier("computer.always")
                }
                Button("Don't allow") { use.answer(.no, to: q.id) }.buttonStyle(PresenceSecondaryButtonStyle())
                    .accessibilityIdentifier("computer.no")
            }
        }
        .frame(width: 400, alignment: .leading)
    }

    private func phone(_ q: ScreenShare.Question) -> some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            HStack(alignment: .top, spacing: Theme.Space.sm) {
                StateIndicator(kind: .ask, size: 14).padding(.top, 3)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Let \(q.name) see and control this Mac?")
                        .font(Theme.TextStyle.cardTitle)
                        .foregroundStyle(Color(Theme.ink))
                    Text("Only if your phone shows the same number, or did before you left it. After this it needs just your face.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Text(q.digits)
                .font(.system(size: 28, weight: .semibold, design: .monospaced))
                .foregroundStyle(Color(Theme.ink))
                .frame(maxWidth: .infinity)
                .accessibilityIdentifier("screen.digits")
            HStack(spacing: Theme.Space.sm) {
                Button("It's the same, allow") { screen.answer(true, to: q) }.buttonStyle(PresencePrimaryButtonStyle())
                    .accessibilityIdentifier("screen.allow")
                Button("Don't allow") { screen.answer(false, to: q) }.buttonStyle(PresenceSecondaryButtonStyle())
                    .accessibilityIdentifier("screen.no")
            }
        }
        .frame(width: 400, alignment: .leading)
    }

    private func watched(_ name: String) -> some View {
        HStack(spacing: Theme.Space.sm) {
            StateIndicator(kind: .on)
            Text("\(name) is connected to this Mac")
                .font(Theme.TextStyle.callout)
                .foregroundStyle(Color(Theme.ink))
            Button("Stop") { screen.stop("Stopped on your Mac.") }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
                .accessibilityIdentifier("screen.stop")
        }
    }

    private func working(_ w: ComputerUse.Work) -> some View {
        HStack(spacing: Theme.Space.sm) {
            StateIndicator(kind: .on)
            Text("\(w.agent) is using \(w.app)")
                .font(Theme.TextStyle.callout)
                .foregroundStyle(Color(Theme.ink))
            Button("Take over") { use.takeOver() }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
                .accessibilityIdentifier("computer.takeOver")
            stop
        }
    }

    private func held(_ w: ComputerUse.Work?) -> some View {
        HStack(spacing: Theme.Space.sm) {
            StateIndicator(kind: .quiet)
            Text(w.map { "You have taken over. \($0.agent) waits." } ?? "You have taken over. Agents wait.")
                .font(Theme.TextStyle.callout)
                .foregroundStyle(Color(Theme.ink))
            Button("Hand back") { use.handBack() }.buttonStyle(PresencePrimaryButtonStyle()).controlSize(.small)
                .accessibilityIdentifier("computer.handBack")
            stop
        }
    }

    private var stop: some View {
        Button("Stop") { use.stop() }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
            .accessibilityIdentifier("computer.stop")
    }
}
