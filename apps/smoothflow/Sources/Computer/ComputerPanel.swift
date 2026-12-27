import AppKit
import Combine
import SwiftUI

/// A small panel over everything, top right: the question whether an agent may use an
/// app, or who is using what, with Stop. It never takes the keyboard.
@MainActor
final class ComputerPanel {
    private let use: ComputerUse
    private let panel: NSPanel
    private var watching: AnyCancellable?

    init(use: ComputerUse) {
        self.use = use
        panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = false
        panel.setAccessibilityIdentifier("computer.panel")
        let host = NSHostingView(rootView: ComputerPanelView(use: use))
        host.sizingOptions = [.intrinsicContentSize]
        panel.contentView = host
        watching = use.$question.combineLatest(use.$work).receive(on: DispatchQueue.main).sink { [weak self] q, w in
            self?.place(isShown: q != nil || w != nil, isAsking: q != nil)
        }
    }

    private func place(isShown: Bool, isAsking: Bool) {
        guard isShown, let screen = NSScreen.main, let host = panel.contentView else { return panel.orderOut(nil) }
        host.layoutSubtreeIfNeeded()
        let size = host.fittingSize, area = screen.visibleFrame
        panel.setFrame(NSRect(x: area.maxX - size.width - 16, y: area.maxY - size.height - 16, width: size.width, height: size.height), display: true)
        let wasShown = panel.isVisible
        panel.orderFrontRegardless()
        if isAsking, !wasShown { NSSound(named: "Ping")?.play() }
    }
}

struct ComputerPanelView: View {
    @ObservedObject var use: ComputerUse

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        Group {
            if let q = use.question { asking(q) } else if let w = use.work { working(w) }
        }
        .padding(Theme.Space.md)
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(use.question == nil ? Theme.borderStrong : Theme.amberBorder), lineWidth: 1))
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
                Button("Allow for an hour") { use.answer(.once) }.buttonStyle(PresencePrimaryButtonStyle())
                    .accessibilityIdentifier("computer.once")
                if !q.isSensitive {
                    Button("Always allow \(q.app)") { use.answer(.always) }.buttonStyle(PresenceSecondaryButtonStyle())
                        .accessibilityIdentifier("computer.always")
                }
                Button("Don't allow") { use.answer(.no) }.buttonStyle(PresenceSecondaryButtonStyle())
                    .accessibilityIdentifier("computer.no")
            }
        }
        .frame(width: 400, alignment: .leading)
    }

    private func working(_ w: ComputerUse.Work) -> some View {
        HStack(spacing: Theme.Space.sm) {
            StateIndicator(kind: .on)
            Text("\(w.agent) is using \(w.app)")
                .font(Theme.TextStyle.callout)
                .foregroundStyle(Color(Theme.ink))
            Button("Stop") { use.stop() }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
                .accessibilityIdentifier("computer.stop")
        }
    }
}

/// Settings ▸ Permissions: the apps every agent may use.
struct ComputerAllowedList: View {
    @ObservedObject var use: ComputerUse

    var body: some View {
        if !use.alwaysAllowed.isEmpty {
            VStack(alignment: .leading, spacing: Theme.Space.sm) {
                Text("APPS AGENTS MAY ALWAYS USE")
                    .font(Theme.TextStyle.sectionHeader)
                    .tracking(0.7)
                    .foregroundStyle(Color(Theme.faint))
                ForEach(use.alwaysAllowed, id: \.self) { id in
                    HStack {
                        Text(Self.name(id)).font(Theme.TextStyle.body).foregroundStyle(Color(Theme.ink))
                        Spacer()
                        Button("Ask again") { use.forget(id) }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
                    }
                }
            }
        }
    }

    static func name(_ bundleId: String) -> String {
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleId)?.deletingPathExtension().lastPathComponent ?? bundleId
    }
}
