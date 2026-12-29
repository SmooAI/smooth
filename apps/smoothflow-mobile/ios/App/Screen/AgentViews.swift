import SwiftUI

/// Who uses the Mac, above the bar of its screen, with what the person can do about it.
struct AgentStrip: View {
    let screen: MacScreen
    let agents: ScreenTalk.Agents

    var body: some View {
        if agents.isHeld || agents.work != nil || screen.isWatching {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: FlowTheme.Space.sm) { said.lineLimit(1).fixedSize(); Spacer(minLength: 0); buttons }
                VStack(alignment: .leading, spacing: FlowTheme.Space.xxs) { said.lineLimit(2); buttons }.frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, FlowTheme.Space.md)
            .padding(.vertical, FlowTheme.Space.xs)
            .background(Color.black)
            .overlay(alignment: .top) { Rectangle().fill(.white.opacity(0.18)).frame(height: 1) }
        }
    }

    private var said: some View {
        HStack(spacing: FlowTheme.Space.sm) {
            StateIndicator(kind: agents.isHeld || agents.work == nil ? .quiet : .on, size: 12)
            Text(words)
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(.white)
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("screen.agent")
    }

    private var words: String {
        if agents.isHeld { return agents.work.map { "You have taken over. \($0.agent) waits." } ?? "You have taken over. Agents wait." }
        return agents.work.map { "\($0.agent) is using \($0.app)" } ?? "No agent is at work right now"
    }

    @ViewBuilder private var buttons: some View {
        HStack(spacing: FlowTheme.Space.xs) {
            if agents.isHeld {
                Button("Hand back") { FlowHaptics.answer(); screen.handBack() }
                    .buttonStyle(PillStyle(ground: FlowTheme.coral))
                    .accessibilityIdentifier("screen.agent.handBack")
            } else {
                if screen.isWatching {
                    Button("Whole screen") { screen.watch(false) }.accessibilityIdentifier("screen.agent.whole")
                } else if agents.window != nil {
                    Button("Watch") { screen.watch(true) }.accessibilityIdentifier("screen.agent.watch")
                }
                if agents.work != nil {
                    Button("Take over") { FlowHaptics.answer(); screen.takeOver() }.accessibilityIdentifier("screen.agent.takeOver")
                }
            }
            if agents.isHeld || agents.work != nil {
                Button("Stop") { FlowHaptics.answer(); screen.stopAgents() }.accessibilityIdentifier("screen.agent.stop")
            }
        }
        .buttonStyle(PillStyle(ground: .white.opacity(0.16)))
    }
}

/// On the black of the screen page.
private struct PillStyle: ButtonStyle {
    let ground: Color
    func makeBody(configuration c: Configuration) -> some View {
        c.label
            .font(.callout.weight(.medium))
            .foregroundStyle(.white)
            .lineLimit(1)
            .padding(.horizontal, FlowTheme.Space.md)
            .frame(minHeight: 34)
            .background(ground.opacity(c.isPressed ? 0.6 : 1), in: Capsule())
            .frame(minHeight: FlowTheme.touchTarget)
            .contentShape(Rectangle())
    }
}

/// The question from the Mac's panel, in the same words.
struct AgentQuestion: View {
    let q: ScreenTalk.Agents.Question
    let answer: (ScreenTalk.Answer) -> Void

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                StateIndicator(kind: .ask)
                VStack(alignment: .leading, spacing: FlowTheme.Space.xxs) {
                    Text("\(q.agent) wants to use \(q.app)")
                        .font(FlowTheme.TextStyle.cardTitle)
                        .foregroundStyle(FlowTheme.ink)
                        .accessibilityIdentifier("screen.question")
                    Text(q.isSensitive ? "It could read what is there and act as you. You'll be asked again in an hour." : "It could read what is there, click and type.")
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.muted)
                }
                .fixedSize(horizontal: false, vertical: true)
            }
            // Side by side on a turned phone, which has no height to spare.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: FlowTheme.Space.sm) { choices(isWide: false) }
                VStack(spacing: FlowTheme.Space.sm) { choices(isWide: true) }
            }
        }
        .padding(FlowTheme.Space.lg)
        .frame(maxWidth: 620)
        .background(FlowTheme.surface, in: shape)
        .overlay(shape.strokeBorder(FlowTheme.amberBorder, lineWidth: 1))
        .padding(FlowTheme.Space.sm)
        .frame(maxWidth: .infinity)
        .background(Color.black)
        // Another question is another card, so a second tap can't answer it.
        .id(q.id)
    }

    @ViewBuilder private func choices(isWide: Bool) -> some View {
        Button("Allow for an hour") { say(.once) }.buttonStyle(FlowPrimaryButtonStyle(fullWidth: isWide))
            .accessibilityIdentifier("screen.question.once")
        if !q.isSensitive {
            Button("Until SmoothFlow quits") { say(.always) }.buttonStyle(FlowSecondaryButtonStyle(fullWidth: isWide))
                .accessibilityIdentifier("screen.question.always")
        }
        Button("Don't allow") { say(.no) }.buttonStyle(FlowSecondaryButtonStyle(fullWidth: isWide))
            .accessibilityIdentifier("screen.question.no")
    }

    private func say(_ a: ScreenTalk.Answer) {
        FlowHaptics.answer()
        answer(a)
    }
}

/// On Home: an agent uses the Mac or waits to be let in. A tap shows its window.
struct MacAgentRow: View {
    let now: MacAgents.Now
    let open: () -> Void

    var body: some View {
        Button(action: open) {
            HStack(spacing: FlowTheme.Space.md) {
                StateIndicator(kind: now.question != nil ? .ask : now.held ? .quiet : .on, size: 12)
                Text(now.words)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.ink)
                    .multilineTextAlignment(.leading)
                Spacer(minLength: FlowTheme.Space.sm)
                Image(systemName: "chevron.right").font(.footnote.weight(.semibold)).foregroundStyle(FlowTheme.faint)
            }
            .padding(.horizontal, FlowTheme.Space.md)
            .frame(maxWidth: .infinity, minHeight: 48)
            .background(now.question != nil ? FlowTheme.amberWash : FlowTheme.surface, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(now.question != nil ? FlowTheme.amberBorder : FlowTheme.border, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityHint("Shows it on your Mac's screen")
        .accessibilityIdentifier("home.agent")
    }
}
