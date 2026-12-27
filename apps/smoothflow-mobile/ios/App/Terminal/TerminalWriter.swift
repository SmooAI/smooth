import SwiftUI
import UIKit

/// The line below a terminal where text is written before it is sent, with what
/// iOS offers for that: autocorrect, suggestions, dictation. The terminal itself
/// takes single keys, which can't be corrected any more.
struct TerminalWriter: UIViewRepresentable {
    @Binding var text: String
    let handle: TerminalHandle
    let send: () -> Void

    func makeUIView(context: Context) -> WriterTextView {
        let view = WriterTextView()
        view.delegate = context.coordinator
        view.font = .preferredFont(forTextStyle: .subheadline)
        view.adjustsFontForContentSizeCategory = true
        view.textColor = UIColor(FlowTheme.ink)
        view.tintColor = UIColor(FlowTheme.coral)
        view.backgroundColor = .clear
        view.textContainerInset = UIEdgeInsets(top: 11, left: 8, bottom: 11, right: 8)
        view.returnKeyType = .send
        // Curly quotes and long dashes break commands.
        view.smartQuotesType = .no
        view.smartDashesType = .no
        view.accessibilityIdentifier = "session.terminal.writer"
        view.accessibilityLabel = "Write to the terminal"
        view.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        view.onEmptyDelete = { [handle] in handle.view?.deleteBackward() }
        handle.writer = view
        return view
    }

    func updateUIView(_ view: WriterTextView, context: Context) {
        context.coordinator.parent = self
        if view.text != text { view.text = text }
        handle.writer = view
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: WriterTextView, context: Context) -> CGSize? {
        guard let width = proposal.width, width.isFinite, width > 0 else { return nil }
        let wanted = uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
        return CGSize(width: width, height: min(max(wanted, FlowTheme.touchTarget), 120))
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    @MainActor
    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: TerminalWriter

        init(_ parent: TerminalWriter) { self.parent = parent }

        func textViewDidChange(_ textView: UITextView) { parent.text = textView.text }

        func textView(_ textView: UITextView, shouldChangeTextIn range: NSRange, replacementText typed: String) -> Bool {
            if typed == "\n" {
                // Return takes the correction on offer first, so what is there now counts.
                parent.text = textView.text
                parent.send()
                return false
            }
            // Ctrl is for the terminal: ^R, not an r in the text.
            if typed.count == 1, let view = parent.handle.view, view.ctrlLatched {
                view.insertText(typed)
                return false
            }
            return true
        }
    }
}

final class WriterTextView: UITextView {
    /// Backspace with nothing written: it removes what is in the terminal's own prompt.
    var onEmptyDelete: (() -> Void)?

    override func deleteBackward() {
        if text.isEmpty { onEmptyDelete?() }
        super.deleteBackward()
    }
}
