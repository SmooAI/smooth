import SwiftUI
import UIKit

/// SwiftUI's handle on the UIKit surface: the accessory bar and the keyboard
/// button talk to the view through it.
@MainActor
final class TerminalHandle {
    weak var view: TerminalSurfaceView?
    /// The writing line, while it is shown: typing goes there instead.
    weak var writer: UIView? {
        didSet { view?.writer = writer }
    }

    func write(_ text: String) { view?.write(text) }

    func press(_ key: TerminalAccessoryKey) { view?.press(key) }

    func paste() {
        if let text = UIPasteboard.general.string { view?.pasteText(text) }
    }

    func toggleKeyboard() {
        guard let view else { return }
        let typing = writer ?? view
        if typing.isFirstResponder { _ = typing.resignFirstResponder() } else { _ = typing.becomeFirstResponder() }
    }
}

/// The live terminal for one session (th-a33f6a): a libghostty surface fed by
/// `flow.output`. The first measured grid sends `flow.attach{cols,rows}`, every
/// later change `flow.resize`, and leaving sends `flow.detach`.
struct LiveTerminalView: UIViewRepresentable {
    let client: FlowClient
    let sessionId: String
    /// The `flow.screen` text the view reads to VoiceOver until output arrives.
    let snapshot: String
    let handle: TerminalHandle
    let onLive: () -> Void
    let onCtrlLatch: (Bool) -> Void

    /// False when libghostty could not start; the caller shows the snapshot pane.
    @MainActor static var isAvailable: Bool { GhosttyRuntime.shared.app != nil }

    @MainActor
    final class Coordinator {
        let client: FlowClient
        let sessionId: String
        var attached = false

        init(client: FlowClient, sessionId: String) {
            self.client = client
            self.sessionId = sessionId
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(client: client, sessionId: sessionId) }

    func makeUIView(context: Context) -> TerminalSurfaceView {
        let view = TerminalSurfaceView(sessionId: sessionId)
        let coordinator = context.coordinator
        let client = client
        let id = sessionId
        view.onGrid = { [weak view] cols, rows in
            if coordinator.attached {
                client.resizeTerminal(sessionId: id, cols: cols, rows: rows)
            } else {
                coordinator.attached = true
                client.attachTerminal(sessionId: id, cols: cols, rows: rows) { [weak view] data in view?.feed(data) }
            }
        }
        view.onInput = { data in client.input(sessionId: id, data: data) }
        view.onLive = onLive
        view.onCtrlLatch = onCtrlLatch
        view.snapshotText = snapshot
        handle.view = view
        view.writer = handle.writer
        return view
    }

    func updateUIView(_ view: TerminalSurfaceView, context: Context) {
        if !view.isLive, view.snapshotText != snapshot { view.snapshotText = snapshot }
        handle.view = view
    }

    static func dismantleUIView(_ view: TerminalSurfaceView, coordinator: Coordinator) {
        if coordinator.attached { coordinator.client.detachTerminal(sessionId: coordinator.sessionId) }
        view.dismantle()
    }
}
