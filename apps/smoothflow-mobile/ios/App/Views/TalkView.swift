import SwiftUI

/// What was said with one agent: its words across the page, the person's in bubbles,
/// and what it did in between as a line that opens.
struct TalkView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let talking: Talking
    /// Nil when there is no terminal to show.
    var openTerminal: (() -> Void)?
    /// Work that is opened, by its id.
    @State private var opened: Set<String> = []
    @State private var step: Conversation.Step?
    @State private var isAtEnd = true

    private struct Look: Equatable {
        var isAtEnd: Bool
        var height: CGFloat
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
                    if let conversation = talking.conversation {
                        if !conversation.isStart { earlier(proxy, first: conversation.items.first?.id) }
                        if conversation.items.isEmpty, talking.sent.isEmpty, talking.question == nil {
                            Text("Nothing was said yet.").font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.muted)
                        }
                        ForEach(conversation.items) { row($0, isLast: $0.id == conversation.items.last?.id) }
                        ForEach(talking.sent) { bubble($0.text).opacity(0.6).accessibilityHint("Sent, not read yet") }
                        if let question = talking.question {
                            QuestionCard(question: question, talking: talking, openTerminal: openTerminal)
                        } else if conversation.isWorking {
                            HStack(spacing: FlowTheme.Space.sm) {
                                AuroraSpinner()
                                Text("Working…").font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.muted)
                            }
                            .accessibilityElement(children: .combine)
                            .accessibilityIdentifier("talk.working")
                        }
                    } else if let problem = talking.problem {
                        Text(problem).font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.muted).accessibilityIdentifier("talk.problem")
                    } else {
                        HStack(spacing: FlowTheme.Space.sm) {
                            AuroraSpinner()
                            Text("Reading…").font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.muted)
                        }
                    }
                    Color.clear.frame(height: 1).id("end")
                }
                .padding(.horizontal, FlowTheme.Space.lg)
                .padding(.top, FlowTheme.Space.lg)
            }
            // It opens at the end and stays there while it grows, unless somebody reads further up.
            .defaultScrollAnchor(.bottom)
            .defaultScrollAnchor(.top, for: .alignment)
            .scrollDismissesKeyboard(.interactively)
            .onScrollGeometryChange(for: Look.self) { Look(isAtEnd: $0.visibleRect.maxY >= $0.contentSize.height - 60, height: $0.contentSize.height) } action: { old, now in
                // On iOS 27 the anchor alone loses the end when something long arrives.
                if isAtEnd, !now.isAtEnd, now.height > old.height { proxy.scrollTo("end", anchor: .bottom) } else { isAtEnd = now.isAtEnd }
            }
            .onChange(of: talking.sent.count) { old, new in
                if new > old { proxy.scrollTo("end", anchor: .bottom) }
            }
            .overlay(alignment: .bottom) {
                if !isAtEnd {
                    Button { withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { proxy.scrollTo("end", anchor: .bottom) } } label: {
                        Image(systemName: "arrow.down")
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(talking.question == nil ? FlowTheme.ink : FlowTheme.amber)
                            .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                            .background(FlowTheme.surfaceElevated, in: Circle())
                            .overlay(Circle().strokeBorder(talking.question == nil ? FlowTheme.borderStrong : FlowTheme.amberBorder, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .padding(.bottom, FlowTheme.Space.sm)
                    .accessibilityLabel(talking.question == nil ? "Go to the end" : "Go to the question")
                    .accessibilityIdentifier("talk.end")
                }
            }
        }
        .task(id: ObjectIdentifier(talking)) { await talking.follow() }
        .sheet(item: $step) { StepSheet(step: $0, talking: talking) }
    }

    private func earlier(_ proxy: ScrollViewProxy, first: String?) -> some View {
        Button {
            Task {
                await talking.readEarlier()
                // What was on the screen stays there.
                if let first { proxy.scrollTo(first, anchor: .top) }
            }
        } label: {
            HStack(spacing: FlowTheme.Space.sm) {
                if talking.isReadingEarlier { AuroraSpinner() }
                Text("Show earlier").font(FlowTheme.TextStyle.label).foregroundStyle(FlowTheme.muted)
            }
            .frame(maxWidth: .infinity, minHeight: FlowTheme.touchTarget)
        }
        .buttonStyle(.plain)
        .disabled(talking.isReadingEarlier)
        .accessibilityIdentifier("talk.earlier")
    }

    @ViewBuilder
    private func row(_ item: Conversation.Item, isLast: Bool) -> some View {
        switch item.by {
        case .you:
            bubble(item.text).id(item.id)
        case .agent:
            VStack(alignment: .leading, spacing: 0) {
                MarkdownBlockView(source: item.text, font: FlowTheme.TextStyle.body).textSelection(.enabled)
                if isLast, !talking.isWorking { CopyButton(text: item.text) }
            }
            .contextMenu { Button("Copy", systemImage: "doc.on.doc") { UIPasteboard.general.string = item.text } }
            .id(item.id)
        case .note:
            Text(item.text)
                .font(FlowTheme.TextStyle.caption)
                .foregroundStyle(FlowTheme.muted)
                .frame(maxWidth: .infinity)
                .multilineTextAlignment(.center)
                .id(item.id)
        case .work:
            work(item).id(item.id)
        }
    }

    private func bubble(_ text: String) -> some View {
        let (words, files) = Conversation.parts(of: text)
        return HStack {
            Spacer(minLength: 48)
            VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                if !words.isEmpty {
                    Text(words).font(FlowTheme.TextStyle.body).foregroundStyle(FlowTheme.ink).textSelection(.enabled)
                }
                ForEach(files, id: \.self) { file in
                    Label(file, systemImage: "paperclip").font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.muted).lineLimit(1).truncationMode(.middle)
                        .accessibilityIdentifier("talk.file")
                }
            }
            .padding(.horizontal, FlowTheme.Space.md + 2)
            .padding(.vertical, FlowTheme.Space.sm + 2)
            .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.xl, style: .continuous))
        }
    }

    private func work(_ item: Conversation.Item) -> some View {
        let steps = item.steps ?? []
        let isOpen = opened.contains(item.id)
        return VStack(alignment: .leading, spacing: 0) {
            Button {
                if steps.count == 1 { step = steps[0]; return }
                withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { opened.formSymmetricDifference([item.id]) }
            } label: {
                HStack(spacing: FlowTheme.Space.xs) {
                    Text(item.text).font(FlowTheme.TextStyle.callout).lineLimit(1)
                    if steps.contains(where: \.isFailed) {
                        Image(systemName: "exclamationmark.circle").font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.danger).accessibilityLabel("A step failed")
                    }
                    Image(systemName: "chevron.right")
                        .font(.caption2.weight(.semibold))
                        .rotationEffect(.degrees(isOpen ? 90 : 0))
                        .accessibilityHidden(true)
                    Spacer(minLength: 0)
                }
                .foregroundStyle(FlowTheme.muted)
                .frame(minHeight: 32)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("talk.work")
            .accessibilityValue(steps.count == 1 ? "" : isOpen ? "Open" : "Closed")
            if isOpen {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(steps) { one in
                        Button { step = one } label: {
                            HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                                Image(systemName: one.isFailed ? "xmark" : one.isRunning ? "circle.dotted" : "checkmark")
                                    .font(.caption2.weight(.semibold))
                                    .foregroundStyle(one.isFailed ? FlowTheme.danger : FlowTheme.faint)
                                    .frame(width: 14)
                                    .accessibilityLabel(one.isFailed ? "Failed" : one.isRunning ? "Running" : "Done")
                                Text(one.title).font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.muted).lineLimit(2).multilineTextAlignment(.leading)
                                Spacer(minLength: 0)
                            }
                            .frame(minHeight: 36)
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("talk.step")
                    }
                }
                .padding(.leading, FlowTheme.Space.md)
                .overlay(alignment: .leading) { Rectangle().fill(FlowTheme.border).frame(width: 1) }
            }
        }
    }
}

private struct CopyButton: View {
    let text: String
    @State private var isCopied = false

    var body: some View {
        Button {
            UIPasteboard.general.string = text
            isCopied = true
            Task { try? await Task.sleep(for: .seconds(1.5)); isCopied = false }
        } label: {
            Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                .font(.footnote)
                .foregroundStyle(FlowTheme.muted)
                .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget, alignment: .leading)
                .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(isCopied ? "Copied" : "Copy")
        .accessibilityIdentifier("talk.copy")
    }
}

/// What its terminal asks, with the choices it gives.
private struct QuestionCard: View {
    let question: Conversation.Question
    let talking: Talking
    var openTerminal: (() -> Void)?

    var body: some View {
        FlowSurfaceCard(tone: .attention) {
            VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                HStack(spacing: FlowTheme.Space.sm) {
                    StateIndicator(kind: .ask)
                    Text("\(talking.agent) asks").font(FlowTheme.TextStyle.label).foregroundStyle(FlowTheme.amber)
                }
                if !question.text.isEmpty {
                    // As its terminal shows it, where commands and paths stand.
                    Text(question.text).font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.ink).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                }
                ForEach(question.choices, id: \.place) { place, option in
                    Button {
                        FlowHaptics.answer()
                        Task { await talking.choose(place, of: question) }
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(option.name).font(FlowTheme.TextStyle.cardTitle).foregroundStyle(FlowTheme.ink)
                            if !option.more.isEmpty { Text(option.more).font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.muted) }
                        }
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, minHeight: FlowTheme.touchTarget, alignment: .leading)
                        .padding(.horizontal, FlowTheme.Space.md)
                        .padding(.vertical, FlowTheme.Space.xxs)
                        .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .disabled(talking.isBusy)
                    .accessibilityIdentifier("talk.option.\(place)")
                }
                if question.options.isEmpty {
                    if let openTerminal {
                        Button("Answer in its terminal", action: openTerminal)
                            .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                            .accessibilityIdentifier("talk.terminal")
                    } else {
                        Text("Answer this one in its window on your Mac.").font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.muted)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        // Else its name would be that of everything in it.
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("talk.question")
    }
}

/// One step: what was asked for, and what came back.
private struct StepSheet: View {
    @Environment(\.dismiss) private var dismiss
    let step: Conversation.Step
    let talking: Talking

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
                    if let detail = talking.details[step.id] {
                        part("Asked for", detail.asked)
                        part("Came back", detail.cameBack.isEmpty ? (step.isRunning ? "Still running." : "Nothing.") : detail.cameBack)
                    } else if let said = talking.refusal {
                        Text(said).font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.muted)
                    } else {
                        AuroraSpinner().frame(maxWidth: .infinity)
                    }
                }
                .padding(FlowTheme.Space.lg)
            }
            .background(FlowTheme.ground.ignoresSafeArea())
            .navigationTitle(step.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() }.accessibilityIdentifier("talk.step.done") } }
        }
        .presentationDetents([.medium, .large])
        .task { await talking.detail(of: step) }
    }

    private func part(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
            Text(title).font(FlowTheme.TextStyle.sectionHeader).foregroundStyle(FlowTheme.muted).accessibilityAddTraits(.isHeader)
            Text(text)
                .font(FlowTheme.mono)
                .foregroundStyle(FlowTheme.ink)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(FlowTheme.Space.sm + 2)
                .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
        }
    }
}
