import SwiftUI

// What the overview, a project and an agent are drawn with.

/// Shape says it too, for people who can't tell the colours apart.
struct StateGlyph: View {
    enum State: Int { case ask, on, quiet, done }
    let state: State
    init(_ state: State) { self.state = state }
    init(_ who: Agent?) { state = who.map { !$0.isLive ? .done : $0.needsYou ? .ask : .on } ?? .quiet }

    var body: some View {
        StateIndicator(kind: indicator)
    }

    private var indicator: Theme.Indicator {
        switch state {
        case .ask: .ask
        case .on: .on
        case .quiet: .quiet
        case .done: .done
        }
    }
}

/// How the panels act: through the store, with the answer shown above them.
@MainActor
@Observable
final class BoardActions {
    struct Notice: Equatable { var text: String; var isBad: Bool }
    private(set) var notice: Notice?
    @ObservationIgnored let store: BoardStore
    /// Bring a project or an agent on screen.
    @ObservationIgnored let open: (BoardPlace) -> Void
    /// The Start page, in a folder if one is given.
    @ObservationIgnored let showNew: (String?) -> Void
    let form = StartForm()
    @ObservationIgnored let showFolder: (String) -> Void
    /// A terminal in a folder.
    @ObservationIgnored let openShell: (String) -> Void
    @ObservationIgnored private var fading: Task<Void, Never>?

    init(store: BoardStore, open: @escaping (BoardPlace) -> Void, showNew: @escaping (String?) -> Void,
         showFolder: @escaping (String) -> Void = { _ in }, openShell: @escaping (String) -> Void = { _ in }) {
        self.store = store
        self.open = open
        self.showNew = showNew
        self.showFolder = showFolder
        self.openShell = openShell
    }

    /// The answer, or nil when it didn't work; the notice says why.
    @discardableResult
    func act(_ what: String, _ body: some Encodable, then reread: [Stories.Key?] = []) async -> BoardStore.Answer? {
        let result = await store.act(what, body)
        for key in reread { if let key { await store.read(key) } }
        switch result {
        case let .success(a):
            tell(a.note.map { Notice(text: $0, isBad: false) })
            return a
        case let .failure(said):
            tell(Notice(text: said.text, isBad: true))
            return nil
        }
    }

    /// Closed agents being opened again.
    private(set) var resuming: Set<String> = []

    /// Open a closed agent again, where it left off, and show it.
    func resume(_ agent: Agent) async {
        guard resuming.insert(agent.name).inserted else { return }
        defer { resuming.remove(agent.name) }
        if await act("resume", BoardStore.ResumeBody(agent: agent.name)) != nil { open(.agent(agent.name)) }
    }

    /// Good news goes away by itself.
    func tell(_ next: Notice?) {
        fading?.cancel()
        notice = next
        guard let next, !next.isBad else { return }
        fading = Task { [weak self] in
            try? await Task.sleep(for: .seconds(5))
            if !Task.isCancelled { self?.notice = nil }
        }
    }
}

struct ResumeButton: View {
    let agent: Agent
    let actions: BoardActions

    var body: some View {
        let isBusy = actions.resuming.contains(agent.name)
        Button(isBusy ? "Opening…" : "Resume") { Task { await actions.resume(agent) } }
            .disabled(isBusy)
            .accessibilityLabel("Resume \(agent.name)")
            .accessibilityIdentifier("resume.\(agent.name)")
    }
}

/// What came of the last thing you did, over the page so that nothing moves.
struct NoticeBar: View {
    let actions: BoardActions

    var body: some View {
        if let n = actions.notice {
            let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
            HStack(alignment: .firstTextBaseline, spacing: Theme.Space.sm) {
                Image(systemName: n.isBad ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(n.isBad ? Theme.danger : Theme.online))
                    .accessibilityHidden(true)
                Text(n.text.prefix(1).uppercased() + n.text.dropFirst())
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.ink))
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                Spacer(minLength: Theme.Space.sm)
                Button { actions.tell(nil) } label: {
                    Image(systemName: "xmark")
                        .font(Theme.TextStyle.micro.weight(.semibold))
                        .foregroundStyle(Color(Theme.muted))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close this message")
            }
            .padding(.horizontal, Theme.Space.md)
            .padding(.vertical, Theme.Space.sm + 2)
            .background {
                ZStack {
                    shape.fill(Color(Theme.surfaceElevated))
                    if n.isBad { shape.fill(Color(Theme.dangerWash)) }
                }
            }
            .overlay(shape.strokeBorder(n.isBad ? Color(Theme.danger).opacity(0.45) : Color(Theme.borderStrong), lineWidth: 1))
            .padding(Theme.Space.sm)
            .accessibilityIdentifier("panel.notice")
        }
    }
}

struct PrimaryButton: View {
    let title: String
    var symbol: String?
    /// As wide as the place it is in.
    var isWide = false
    var isEnabled = true
    var action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: Theme.Space.xs) {
                if let symbol { Image(systemName: symbol).accessibilityHidden(true) }
                Text(title)
            }
            .frame(maxWidth: isWide ? .infinity : nil)
        }
            .buttonStyle(PresencePrimaryButtonStyle())
            .disabled(!isEnabled)
    }
}

/// A box to write in. Return sends, ⇧Return makes a line; a half-written text
/// is still there after looking at something else.
struct WritingField: View {
    let hint: String
    @Binding var text: String
    var lines: ClosedRange<Int> = 1 ... 8
    let send: () -> Void
    @FocusState private var isFocused: Bool

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        TextField(hint, text: $text, axis: .vertical)
            .textFieldStyle(.plain)
            .font(Theme.TextStyle.body)
            .foregroundStyle(Color(Theme.ink))
            .focused($isFocused)
            .lineLimit(lines)
            .padding(.horizontal, Theme.Space.md)
            .padding(.vertical, Theme.Space.sm)
            .background(Color(Theme.fieldGround), in: shape)
            .overlay(shape.strokeBorder(Color(isFocused ? Theme.borderFocused : Theme.borderStrong), lineWidth: 1))
            .onSubmit(send)
            .onKeyPress(keys: [.return]) { press in
                guard press.modifiers.contains(.shift) else { return .ignored }
                NSApp.sendAction(#selector(NSTextView.insertNewlineIgnoringFieldEditor(_:)), to: nil, from: nil)
                return .handled
            }
    }
}

extension BoardStore {
    /// Something being written, kept under `id`.
    func draft(_ id: String) -> Binding<String> {
        Binding { self.stories.drafts[id] ?? "" } set: { self.stories.drafts[id] = $0.isEmpty ? nil : $0 }
    }
}

extension String {
    var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
}

/// What an agent asks, and a place to answer it.
struct QuestionCard: View {
    let ask: Job
    let actions: BoardActions
    /// In the overview: say which project, and offer to open it.
    var isListed = false
    var reread: [Stories.Key?] = []
    @State private var isBusy = false

    var body: some View {
        let who = ask.who
        let draft = actions.store.draft("answer:\(who.name)")
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            HStack(spacing: Theme.Space.xs) {
                StateGlyph(.ask)
                Text((isListed ? (ask.project ?? ask.card).map { WorkName.of($0.title) + " · " } ?? "" : "") + "\(who.name) asks")
                    .font(Theme.TextStyle.label.weight(.semibold))
                    .foregroundStyle(Color(Theme.amber))
            }
            if let question = who.question {
                Prose(question)
                WritingField(hint: "Your answer", text: draft) { answer(draft) }
                    .accessibilityIdentifier("question.answer.\(who.name)")
                HStack(spacing: Theme.Space.sm) {
                    PrimaryButton(title: isBusy ? "Sending…" : "Answer", isEnabled: !isBusy && !draft.wrappedValue.trimmed.isEmpty) { answer(draft) }
                    if isListed { openButton }
                }
            } else {
                Text(who.hasTerminal ? "It wants your permission to do something. Its terminal shows what."
                    : "It wants your permission to do something. It runs in a window of its own; look there.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
                if isListed { openButton }
            }
        }
        .padding(isListed ? Theme.Space.lg : Theme.Space.md)
        .padding(.leading, Theme.Space.xxs)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background {
            ZStack {
                shape.fill(Color(Theme.surface))
                shape.fill(Color(Theme.amberWash))
            }
        }
        .overlay(alignment: .leading) {
            Rectangle()
                .fill(Color(Theme.amber))
                .frame(width: 3)
        }
        .clipShape(shape)
        .overlay(shape.strokeBorder(Color(Theme.amberBorder), lineWidth: 1))
    }

    private var openButton: some View {
        Button("Open \(ask.who.name)") { actions.open(.agent(ask.who.name)) }
            .buttonStyle(PresenceSecondaryButtonStyle())
    }

    private func answer(_ draft: Binding<String>) {
        let said = draft.wrappedValue.trimmed
        guard !said.isEmpty, !isBusy, let root = ask.root ?? actions.store.board?.repos.first?.root else { return }
        isBusy = true
        Task {
            let body = BoardStore.SendBody(root: root, to: ask.who.name, body: said, about: ask.about?.id)
            if await actions.act("send", body, then: reread) != nil { draft.wrappedValue = "" }
            isBusy = false
        }
    }
}

/// The box to write in. With nobody running it starts an agent instead.
struct Composer: View {
    let crew: [Agent]
    let actions: BoardActions
    /// What the text belongs to.
    let draftId: String
    var start = "What should it do?"
    /// The leader chosen for this project, offered first.
    var own: String?
    var hint: String?
    /// Nothing can be sent now; `hint` says why.
    var isHeld = false
    /// Stops what the agent is doing. Nil when there is nothing to stop.
    var stop: (() -> Void)?
    var send: ((_ to: String, _ said: String) async -> Bool)?
    var begin: ((_ said: String, _ on: String?) async -> Bool)?
    @State private var to = ""
    @State private var on = ""
    @State private var isBusy = false

    var body: some View {
        let target = crew.first { $0.name == to } ?? crew.first
        let draft = actions.store.draft(draftId)
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            WritingField(hint: hint ?? target.map { "Message \($0.name)" } ?? start, text: draft, lines: 2 ... 8) { go(target, draft) }
                .accessibilityIdentifier("composer.text")
            HStack(spacing: Theme.Space.sm) {
                if crew.count > 1 {
                    HStack(spacing: Theme.Space.xs) {
                        Text("To")
                            .font(Theme.TextStyle.caption)
                            .foregroundStyle(Color(Theme.muted))
                        Picker("To", selection: Binding { target?.name ?? "" } set: { to = $0 }) {
                            ForEach(crew) { Text($0.name).tag($0.name) }
                        }
                        .labelsHidden()
                        .fixedSize()
                    }
                } else if target == nil {
                    let harnesses = actions.store.board?.harnesses ?? []
                    HStack(spacing: Theme.Space.xs) {
                        Text("On")
                            .font(Theme.TextStyle.caption)
                            .foregroundStyle(Color(Theme.muted))
                        Picker("On", selection: Binding { on.isEmpty && own == nil ? harnesses.first ?? "" : on } set: { on = $0 }) {
                            if let own { Text(own).tag("") }
                            ForEach(harnesses, id: \.self) { Text(harnessTitle($0)).tag($0) }
                        }
                        .labelsHidden()
                        .fixedSize()
                    }
                }
                Spacer()
                if let stop, !isBusy, draft.wrappedValue.trimmed.isEmpty {
                    Button("Stop", systemImage: "stop.fill", action: stop)
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .accessibilityIdentifier("composer.stop")
                } else {
                    PrimaryButton(title: target == nil ? (isBusy ? "Starting…" : "Start an agent") : isBusy ? "Sending…" : "Send",
                                  isEnabled: !isBusy && !isHeld && !draft.wrappedValue.trimmed.isEmpty) { go(target, draft) }
                        .accessibilityIdentifier("composer.send")
                }
            }
            .controlSize(.small)
        }
    }

    private func go(_ target: Agent?, _ draft: Binding<String>) {
        let said = draft.wrappedValue.trimmed
        guard !said.isEmpty, !isBusy, !isHeld else { return }
        isBusy = true
        Task {
            let picked = on.isEmpty && own == nil ? actions.store.board?.harnesses.first : on.isEmpty ? nil : on
            let isDone = if let target { await send?(target.name, said) ?? false } else { await begin?(said, picked) ?? false }
            if isDone { draft.wrappedValue = "" }
            isBusy = false
        }
    }
}

/// What was said and what happened. Follows the end unless the person scrolled up.
struct StoryLog<Tail: View>: View {
    let about: String
    let lines: [Story.Line]?
    @ViewBuilder var tail: Tail

    private static var end: String { "end" }

    var body: some View {
        ScrollViewReader { reader in
            log
                // The anchor holds the bottom only until something longer arrives.
                .onChange(of: lines?.last?.id) { withAnimation(.easeOut(duration: 0.15)) { reader.scrollTo(Self.end, anchor: .bottom) } }
        }
    }

    /// The text keeps its width whether or not a scroll bar takes room beside it.
    /// Otherwise the bar narrows the text, the new height hides the bar, and the
    /// two chase each other until the app stops answering.
    static func textWidth(in width: CGFloat, style: NSScroller.Style = NSScroller.preferredScrollerStyle) -> CGFloat {
        max(0, width - (style == .legacy ? NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy) : 0))
    }

    private var log: some View {
        GeometryReader { room in
            lines(width: Self.textWidth(in: room.size.width))
        }
    }

    private func lines(width: CGFloat) -> some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: Theme.Space.md) {
                if lines == nil {
                    Text("Reading…")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                }
                if !about.trimmed.isEmpty {
                    briefCard(about)
                }
                ForEach(lines ?? []) { l in
                    if let said = l.said {
                        bubble(isMine: said.isMine) {
                            HStack(spacing: Theme.Space.xs) {
                                Text(said.isMine ? "to \(said.by)" : said.by)
                                    .font(Theme.TextStyle.label)
                                    .foregroundStyle(Color(said.isMine ? Theme.muted : Theme.ink))
                                Text("· \(l.at)")
                                    .font(Theme.TextStyle.micro)
                                    .monospacedDigit()
                                    .foregroundStyle(Color(Theme.faint))
                            }
                            Prose(l.text)
                        }
                    } else {
                        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.sm) {
                            Circle()
                                .fill(Color(Theme.borderStrong))
                                .frame(width: 4.5, height: 4.5)
                                .alignmentGuide(.firstTextBaseline) { d in d[VerticalAlignment.center] + 3 }
                            Text(l.at)
                                .font(Theme.TextStyle.micro)
                                .monospacedDigit()
                                .foregroundStyle(Color(Theme.faint))
                            Prose(l.text)
                                .foregroundStyle(Color(Theme.muted))
                        }
                        .padding(.horizontal, Theme.Space.xxs)
                    }
                }
                tail
                Color.clear.frame(height: 1).id(Self.end)
            }
            .padding(Theme.Space.lg)
            .frame(width: width, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .defaultScrollAnchor(.bottom)
    }

    private func briefCard(_ text: String) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        return Prose(text)
            .padding(.horizontal, Theme.Space.md)
            .padding(.vertical, Theme.Space.sm + 2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(Theme.surface), in: shape)
            .overlay(alignment: .leading) {
                Rectangle().fill(Color(Theme.borderStrong)).frame(width: 2.5)
            }
            .clipShape(shape)
            .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }

    private func bubble(isMine: Bool, @ViewBuilder _ content: () -> some View) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        return VStack(alignment: .leading, spacing: Theme.Space.xs, content: content)
            .padding(.horizontal, Theme.Space.md)
            .padding(.vertical, Theme.Space.sm + 2)
            .background(Color(isMine ? Theme.surfaceElevated : Theme.surface), in: shape)
            .overlay(shape.strokeBorder(Color(isMine ? Theme.borderStrong : Theme.border), lineWidth: 1))
            .frame(maxWidth: .infinity, alignment: isMine ? .trailing : .leading)
            .padding(isMine ? .leading : .trailing, Theme.Space.xl)
    }
}
