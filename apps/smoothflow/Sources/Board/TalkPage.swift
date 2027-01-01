import SwiftUI

/// What was said with one agent: its words across the page, the person's in bubbles,
/// and what it did in between as a line that opens. The phone has the same.
struct TalkPage: View {
    let talking: Talking
    let job: Job
    let actions: BoardActions
    /// What to read again when a question sent with `th` is answered.
    var reread: [Stories.Key?] = []
    @State private var isAtEnd = true
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let end = "end"

    var body: some View {
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
                // See `StoryLog.textWidth`.
                GeometryReader { room in
                    page(proxy, width: StoryLog<EmptyView>.textWidth(in: room.size.width))
                }
                .overlay(alignment: .bottom) {
                    if !isAtEnd { toTheEnd(proxy) }
                }
            }
            PresenceDivider()
            foot.padding(Theme.Space.md)
        }
        .task(id: ObjectIdentifier(talking)) { await talking.follow() }
        .onChange(of: talking.refusal) { _, said in
            guard let said else { return }
            actions.tell(.init(text: said, isBad: true))
            talking.refusal = nil
        }
        .onChange(of: talking.note) { _, said in if let said { actions.tell(.init(text: said, isBad: false)) } }
    }

    private func page(_ proxy: ScrollViewProxy, width: CGFloat) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.md) {
                if let conversation = talking.conversation {
                    if !conversation.isStart { earlier(proxy, first: conversation.items.first?.id) }
                    if conversation.items.isEmpty, talking.sent.isEmpty, question == nil { quiet("Nothing was said yet.") }
                    ForEach(conversation.items) { item in
                        TalkRow(item: item, isLast: item.id == conversation.items.last?.id && !talking.isWorking, talking: talking).id(item.id)
                    }
                    ForEach(talking.sent) { TalkBubble(text: $0.text).opacity(0.6).accessibilityHint("Sent, not read yet") }
                    if let question {
                        TerminalQuestion(question: question, talking: talking, hasTerminal: job.who.hasTerminal)
                    } else if conversation.isWorking {
                        busy("Working…").accessibilityIdentifier("talk.working")
                    }
                } else if let problem = talking.problem {
                    quiet(problem).accessibilityIdentifier("talk.problem")
                } else {
                    busy("Reading…")
                }
                // One it sent, instead of asking in its terminal.
                if question == nil, job.who.question != nil { QuestionCard(ask: job, actions: actions, reread: reread) }
                Color.clear.frame(height: 1).id(Self.end)
            }
            .padding(Theme.Space.lg)
            .frame(width: width, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .modifier(StaysAtEnd(isAtEnd: $isAtEnd, length: [talking.conversation?.items.last?.id, talking.conversation?.items.last?.text, question?.id]) {
            proxy.scrollTo(Self.end, anchor: .bottom)
        })
        .onChange(of: talking.sent.count) { old, new in
            if new > old { proxy.scrollTo(Self.end, anchor: .bottom) }
        }
    }

    private var question: Conversation.Question? { talking.question }

    private func quiet(_ text: String) -> some View {
        Text(text).font(Theme.TextStyle.callout).foregroundStyle(Color(Theme.muted)).fixedSize(horizontal: false, vertical: true)
    }

    private func busy(_ text: String) -> some View {
        HStack(spacing: Theme.Space.sm) {
            ProgressView().controlSize(.small)
            quiet(text)
        }
        .accessibilityElement(children: .combine)
    }

    private func toTheEnd(_ proxy: ScrollViewProxy) -> some View {
        Button { withAnimation(Theme.transition(reduceMotion: reduceMotion)) { proxy.scrollTo(Self.end, anchor: .bottom) } } label: {
            Image(systemName: "arrow.down")
                .font(Theme.TextStyle.label.weight(.semibold))
                .foregroundStyle(Color(question == nil ? Theme.ink : Theme.amber))
                .frame(width: 30, height: 30)
                .background(Color(Theme.surfaceElevated), in: Circle())
                .overlay(Circle().strokeBorder(Color(question == nil ? Theme.borderStrong : Theme.amberBorder), lineWidth: 1))
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .padding(.bottom, Theme.Space.sm)
        .help(question == nil ? "Go to the end" : "Go to the question")
        .accessibilityLabel(question == nil ? "Go to the end" : "Go to the question")
        .accessibilityIdentifier("talk.end")
    }

    private func earlier(_ proxy: ScrollViewProxy, first: String?) -> some View {
        Button(talking.isReadingEarlier ? "Reading…" : "Show earlier") {
            Task {
                await talking.readEarlier()
                // What was on the screen stays there.
                if let first { proxy.scrollTo(first, anchor: .top) }
            }
        }
        .buttonStyle(PresenceSecondaryButtonStyle())
        .controlSize(.small)
        .disabled(talking.isReadingEarlier)
        .frame(maxWidth: .infinity)
        .accessibilityIdentifier("talk.earlier")
    }

    @ViewBuilder
    private var foot: some View {
        if job.who.isLive {
            Composer(crew: [job.who], actions: actions, draftId: "to:\(job.who.name)",
                     hint: question.map { $0.takesWords ? "Or write your own answer" : "Answer above first" },
                     isHeld: question?.takesWords == false,
                     stop: talking.isWorking && talking.conversation?.canType == true && question == nil ? { Task { await talking.stop() } } : nil,
                     send: { _, text in await talking.say(text) })
        } else {
            ResumeButton(agent: job.who, actions: actions).buttonStyle(PresencePrimaryButtonStyle())
        }
    }
}

/// Opens at the end and stays there while it grows, unless the person reads further up.
private struct StaysAtEnd: ViewModifier {
    @Binding var isAtEnd: Bool
    /// Changes when it grows.
    let length: [String?]
    let go: () -> Void

    private struct Look: Equatable {
        var isAtEnd: Bool
        var height: CGFloat
    }

    func body(content: Content) -> some View {
        if #available(macOS 15, *) {
            content
                .defaultScrollAnchor(.bottom)
                .defaultScrollAnchor(.top, for: .alignment)
                .onScrollGeometryChange(for: Look.self) { Look(isAtEnd: $0.visibleRect.maxY >= $0.contentSize.height - 60, height: $0.contentSize.height) } action: { old, now in
                    // The anchor alone loses the end when something long arrives.
                    if old.isAtEnd, !now.isAtEnd, now.height > old.height { go() } else { isAtEnd = now.isAtEnd }
                }
        } else {
            // Nothing tells where it is scrolled to, so it follows, as messages do.
            content.defaultScrollAnchor(.bottom).onChange(of: length) { go() }
        }
    }
}

private struct TalkBubble: View {
    let text: String

    var body: some View {
        let (words, files) = Conversation.parts(of: text)
        HStack(spacing: 0) {
            Spacer(minLength: Theme.Space.xxl)
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                if !words.isEmpty {
                    Text(words).font(Theme.TextStyle.body).foregroundStyle(Color(Theme.ink)).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                }
                ForEach(files, id: \.self) { file in
                    Label(file, systemImage: "paperclip").font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.muted)).lineLimit(1).truncationMode(.middle)
                }
            }
            .padding(.horizontal, Theme.Space.md)
            .padding(.vertical, Theme.Space.sm)
            .background(Color(Theme.surfaceElevated), in: RoundedRectangle(cornerRadius: Theme.Radius.xl, style: .continuous))
        }
    }
}

private struct TalkRow: View {
    let item: Conversation.Item
    /// The last thing it said, when it is done.
    let isLast: Bool
    let talking: Talking

    var body: some View {
        switch item.by {
        case .you:
            TalkBubble(text: item.text)
        case .agent:
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Prose(item.text)
                if isLast { CopyButton(text: item.text) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contextMenu { Button("Copy") { copyToClipboard(item.text) } }
        case .note:
            Text(item.text)
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.muted))
                .multilineTextAlignment(.center)
                .frame(maxWidth: .infinity)
        case .work:
            TalkWork(item: item, talking: talking)
        }
    }
}

private func copyToClipboard(_ text: String) {
    NSPasteboard.general.clearContents()
    NSPasteboard.general.setString(text, forType: .string)
}

private struct CopyButton: View {
    let text: String
    @State private var isCopied = false

    var body: some View {
        Button {
            copyToClipboard(text)
            isCopied = true
            Task { try? await Task.sleep(for: .seconds(1.5)); isCopied = false }
        } label: {
            Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.muted))
                .frame(width: 24, height: 24, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Copy")
        .accessibilityLabel(isCopied ? "Copied" : "Copy")
        .accessibilityIdentifier("talk.copy")
    }
}

/// What it did between two things it said: a line, its steps, and what each was about.
private struct TalkWork: View {
    let item: Conversation.Item
    let talking: Talking
    @State private var isOpen = false
    /// The step that is opened.
    @State private var shown: String?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let steps = item.steps ?? []
        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            Button { withAnimation(Theme.transition(reduceMotion: reduceMotion)) { toggle(steps) } } label: {
                HStack(spacing: Theme.Space.xs) {
                    Text(item.text).font(Theme.TextStyle.callout).lineLimit(1)
                    if steps.contains(where: \.isFailed) {
                        Image(systemName: "exclamationmark.circle").font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.danger)).accessibilityLabel("A step failed")
                    }
                    Image(systemName: "chevron.right")
                        .font(Theme.TextStyle.micro.weight(.semibold))
                        .rotationEffect(.degrees(isOpen ? 90 : 0))
                        .accessibilityHidden(true)
                    Spacer(minLength: 0)
                }
                .foregroundStyle(Color(Theme.muted))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("talk.work")
            .accessibilityValue(isOpen ? "Open" : "Closed")
            if isOpen {
                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    ForEach(steps) { one in
                        if steps.count > 1 { line(one) }
                        if shown == one.id { StepDetail(step: one, talking: talking) }
                    }
                }
                .padding(.leading, Theme.Space.md)
                .padding(.vertical, Theme.Space.xxs)
                .overlay(alignment: .leading) { Rectangle().fill(Color(Theme.border)).frame(width: 1) }
            }
        }
    }

    private func toggle(_ steps: [Conversation.Step]) {
        isOpen.toggle()
        // A list of one is one click too many.
        if steps.count == 1 { shown = isOpen ? steps[0].id : nil }
    }

    private func line(_ one: Conversation.Step) -> some View {
        Button { withAnimation(Theme.transition(reduceMotion: reduceMotion)) { shown = shown == one.id ? nil : one.id } } label: {
            HStack(alignment: .firstTextBaseline, spacing: Theme.Space.sm) {
                Image(systemName: one.isFailed ? "xmark" : one.isRunning ? "circle.dotted" : "checkmark")
                    .font(Theme.TextStyle.micro.weight(.semibold))
                    .foregroundStyle(Color(one.isFailed ? Theme.danger : Theme.faint))
                    .frame(width: 12)
                    .accessibilityLabel(one.isFailed ? "Failed" : one.isRunning ? "Running" : "Done")
                Text(one.title).font(Theme.TextStyle.callout).foregroundStyle(Color(Theme.muted)).lineLimit(2).multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("talk.step")
    }
}

/// What was asked for in one step, and what came back.
private struct StepDetail: View {
    let step: Conversation.Step
    let talking: Talking

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            if let detail = talking.details[step.id] {
                part(detail.asked)
                if detail.cameBack.isEmpty {
                    Text(step.isRunning ? "Still running." : "Nothing came back.").font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.muted))
                } else {
                    part(detail.cameBack)
                }
            } else {
                Text("Reading…").font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.muted))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        // Once more when it is through.
        .task(id: step.isRunning) { await talking.detail(of: step) }
    }

    private func part(_ text: String) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous)
        return ViewThatFits(in: .vertical) {
            words(text)
            ScrollView { words(text) }
        }
        .frame(maxHeight: 220)
        .background(Color(Theme.fieldGround), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }

    private func words(_ text: String) -> some View {
        Text(text)
            .font(Theme.mono(.caption))
            .foregroundStyle(Color(Theme.ink))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(Theme.Space.sm)
    }
}

/// What its terminal asks, with the choices it gives.
private struct TerminalQuestion: View {
    let question: Conversation.Question
    let talking: Talking
    let hasTerminal: Bool

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            HStack(spacing: Theme.Space.xs) {
                StateGlyph(.ask)
                Text("\(talking.agent) asks").font(Theme.TextStyle.label.weight(.semibold)).foregroundStyle(Color(Theme.amber))
            }
            if !question.text.isEmpty {
                Text(question.text).font(Theme.TextStyle.callout).foregroundStyle(Color(Theme.ink)).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            }
            ForEach(question.choices, id: \.place) { place, option in
                Button { Task { await talking.choose(place, of: question) } } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(option.name).font(Theme.TextStyle.label).foregroundStyle(Color(Theme.ink))
                        if !option.more.isEmpty { Text(option.more).font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.muted)) }
                    }
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, Theme.Space.md)
                    .padding(.vertical, Theme.Space.sm)
                    .background(Color(Theme.surfaceElevated), in: RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous).strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(talking.isBusy)
                .accessibilityIdentifier("talk.option.\(place)")
            }
            if question.options.isEmpty {
                Text(hasTerminal ? "Answer this one in its terminal." : "Answer this one in the window it runs in.")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
            }
        }
        .padding(Theme.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background {
            ZStack {
                shape.fill(Color(Theme.surface))
                shape.fill(Color(Theme.amberWash))
            }
        }
        .overlay(shape.strokeBorder(Color(Theme.amberBorder), lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("talk.question")
    }
}
