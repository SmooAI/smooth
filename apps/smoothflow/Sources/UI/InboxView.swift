import AppKit
import SwiftUI

/// ⌘I — what needs you, in order. Cards per attention reason, then finished,
/// then a quiet "working" list. All decisions go back as flow frames.
struct InboxView: View {
    @ObservedObject var store: FlowStore
    @ObservedObject var app: AppController
    /// th-883ce9: the finished session whose Close confirm sheet is up.
    @State private var closing: Session?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.xl) {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    Text("Inbox · what needs you, in order")
                        .font(Theme.TextStyle.sectionTitle)
                        .foregroundStyle(Color(Theme.ink))
                    Text("⌘I toggles · every attention behavior is a setting")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                }

                group("NEEDS YOU · \(store.needsYou.count)") {
                    if store.needsYou.isEmpty { quiet("Nothing needs you.") }
                    ForEach(store.needsYou) { s in attentionCard(s) }
                }

                group("FINISHED · \(store.finished.count)") {
                    if store.finished.isEmpty { quiet("Nothing finished yet.") }
                    ForEach(store.finished) { s in finishedCard(s) }
                    ForEach(Array(store.fanOuts.values), id: \.id) { f in fanOutCard(f) }
                }

                group("WORKING · \(store.working.count) · quiet") {
                    if store.working.isEmpty {
                        quiet("Nothing working right now.")
                    } else {
                        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
                        VStack(alignment: .leading, spacing: 0) {
                            ForEach(Array(store.working.enumerated()), id: \.element.id) { idx, s in
                                if idx > 0 { PresenceDivider() }
                                HStack(spacing: Theme.Space.sm) {
                                    StateDot(session: s)
                                    Text(s.tabTitle)
                                        .font(Theme.TextStyle.callout)
                                        .foregroundStyle(Color(Theme.ink))
                                    Spacer()
                                    Text(Theme.relative(s.updatedAt))
                                        .font(Theme.TextStyle.micro)
                                        .monospacedDigit()
                                        .foregroundStyle(Color(Theme.faint))
                                }
                                .padding(.horizontal, Theme.Space.md)
                                .padding(.vertical, Theme.Space.sm)
                            }
                        }
                        .background(Color(Theme.surface), in: shape)
                        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
                    }
                }

                Text("State comes from Claude Code hooks (Stop, Notification, PermissionRequest, PreCompact), not from watching the screen.")
                    .font(Theme.TextStyle.micro)
                    .foregroundStyle(Color(Theme.faint))
            }
            .padding(Theme.Space.xl)
        }
        .frame(minWidth: 540, minHeight: 420)
        .background(Color(Theme.ground))
        .sheet(item: $closing) { s in
            CloseSessionSheet(session: s, handoff: app.handoffs[s.id]) { closePearl, removeWorktree in
                app.close(s, closePearl: closePearl, removeWorktree: removeWorktree)
            }
        }
    }

    private func group<C: View>(_ title: String, @ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            Text(title)
                .font(Theme.TextStyle.sectionHeader)
                .tracking(0.7)
                .foregroundStyle(Color(Theme.faint))
            c()
        }
    }

    private func quiet(_ t: String) -> some View {
        Text(t)
            .font(Theme.TextStyle.callout)
            .foregroundStyle(Color(Theme.faint))
    }

    @ViewBuilder
    private func attentionCard(_ s: Session) -> some View {
        let a = s.attention
        card(isAttention: true, id: "inbox.card.\(s.id)") {
            switch a?.reason {
            case .permission:
                title("Permission request", s, indicator: .ask)
                codeBlock(a?.detail ?? "")
                HStack(spacing: Theme.Space.sm) {
                    Button("Allow") { app.approve(s, .allow) }
                        .buttonStyle(PresencePrimaryButtonStyle())
                        .keyboardShortcut("a", modifiers: [])
                        .accessibilityIdentifier("inbox.allow.\(s.id)")
                    Button("Deny") { app.approve(s, .deny) }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .keyboardShortcut("d", modifiers: [])
                        .accessibilityIdentifier("inbox.deny.\(s.id)")
                    Button("Allow for session") { app.approve(s, .allowSession) }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .accessibilityIdentifier("inbox.allowSession.\(s.id)")
                    Spacer()
                    Button("Open session") { app.focus(s.id); app.toggleInbox() }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                }
            case .question:
                title("Question", s, indicator: .ask)
                Text(a?.detail ?? "")
                    .font(Theme.TextStyle.body)
                    .foregroundStyle(Color(Theme.ink))
                HStack {
                    Button("Open session") { app.focus(s.id); app.toggleInbox() }
                        .buttonStyle(PresencePrimaryButtonStyle())
                }
            case .usageLimit:
                title("Usage limit" + (a?.resumeDate.map { " · resumes itself at \(AttentionNotifier.timeFormatter.string(from: $0))" } ?? ""), s, indicator: .ask)
                Text("Claude Code hit the usage limit. The session resumes on its own when the limit resets. Nothing to do unless you want it sooner.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    Button("Open session") { app.focus(s.id); app.toggleInbox() }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                }
            case .held:
                title("FYI · idle session held by another process", s, indicator: .ask)
                codeBlock(a?.detail ?? "owned by pid \(a?.pid.map(String.init) ?? "?")")
                HStack(spacing: Theme.Space.sm) {
                    Button("Kill and resume here") { app.kill(s, resume: true) }
                        .buttonStyle(PresenceDestructiveButtonStyle())
                    Button("Leave it") { app.markRead(s.id) }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                }
            case .crashed:
                title("Crashed", s, indicator: .dead)
                Text(a?.detail ?? "gave up after 3 relaunches")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                HStack(spacing: Theme.Space.sm) {
                    Button("Resume") { app.kill(s, resume: true) }
                        .buttonStyle(PresencePrimaryButtonStyle())
                    Button("Open session") { app.focus(s.id); app.toggleInbox() }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                }
            case .restorable:
                title("Waiting for you to resume it", s, indicator: .ask)
                Text(a?.detail ?? "")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                HStack(spacing: Theme.Space.sm) {
                    Button("Resume") { app.kill(s, resume: true) }
                        .buttonStyle(PresencePrimaryButtonStyle())
                    Button("Open session") { app.focus(s.id); app.toggleInbox() }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                }
            default:
                title("Needs you", s, indicator: .ask)
                HStack {
                    Button("Open session") { app.focus(s.id); app.toggleInbox() }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                }
            }
        }
    }

    private func codeBlock(_ text: String) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous)
        return Text(text)
            .font(Theme.mono(.callout))
            .foregroundStyle(Color(Theme.ink))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, Theme.Space.md)
            .padding(.vertical, Theme.Space.sm)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(Theme.fieldGround), in: shape)
            .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }

    private func finishedCard(_ s: Session) -> some View {
        let h = app.handoffs[s.id]
        return card(isAttention: false, id: "inbox.finished.\(s.id)") {
            title(s.tabTitle, s, indicator: Theme.indicator(for: s))
            if let pr = h?.pr, let n = pr.number {
                Text("PR #\(n)" + (pr.ci.map { " · CI \($0)" } ?? ""))
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
            }
            if let dirty = h?.handoff?.dirty, !dirty.isEmpty {
                Text("\(dirty.count) dirty files")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
            }
            if s.state == .dead {
                Text("died · exit \(s.exitCode.map(String.init) ?? "?")")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.danger))
            }
            HStack(spacing: Theme.Space.sm) {
                Button("Review diff") { app.focus(s.id); app.showTab(.diff); app.toggleInbox() }
                Button("Merge") { app.merge(s) }.disabled(h?.pr?.url == nil)
                Button("Open session") { app.focus(s.id); app.toggleInbox() }
                Spacer()
                // Close = pearl closed + merged worktree gone + row dropped
                // (th-883ce9). Quiet, at the end: the affirmative act is on the sheet.
                Button("Close…") { closing = s }.accessibilityIdentifier("inbox.close.\(s.id)")
            }
            .buttonStyle(PresenceSecondaryButtonStyle())
            if let r = app.closeRefusals[s.id] { refusal(s, r) }
        }
        .task { await app.loadHandoff(for: s.id) }
    }

    /// The engine refused (dirty or unmerged worktree, nothing touched): say
    /// why in its words, and offer force — the one destructive path, and only
    /// after the reason was read. Amber is for "needs you"; this is not that.
    private func refusal(_ s: Session, _ r: CloseRefusal) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        return VStack(alignment: .leading, spacing: Theme.Space.sm) {
            Text("Not closed: \(r.message)")
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.ink))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("inbox.close.refusal.\(s.id)")
            HStack(spacing: Theme.Space.sm) {
                Button("Force close") { app.forceClose(s) }
                    .buttonStyle(PresenceDestructiveButtonStyle())
                    .accessibilityIdentifier("inbox.close.force.\(s.id)")
                Button("Keep it") { app.dismissCloseRefusal(s.id) }
                    .buttonStyle(PresenceSecondaryButtonStyle())
            }
        }
        .padding(Theme.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(Theme.dangerWash), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.danger).opacity(0.4), lineWidth: 1))
        .padding(.top, Theme.Space.xxs)
    }

    private func fanOutCard(_ f: FanOut) -> some View {
        let cands = (store.fanOutCandidates[f.id] ?? []).compactMap { store.sessions[$0] }
        let done = cands.filter { $0.state == .done }.count
        return card(isAttention: false) {
            Text("Fan-out: \(f.prompt.prefix(60))")
                .font(Theme.TextStyle.cardTitle)
                .foregroundStyle(Color(Theme.ink))
            Text("\(done) of \(cands.count) candidates done")
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.muted))
            HStack {
                Button("Compare") { app.showFanOut(existing: f.id) }
                    .buttonStyle(PresenceSecondaryButtonStyle())
            }
        }
    }

    private func title(_ t: String, _ s: Session, indicator: Theme.Indicator) -> some View {
        HStack(spacing: Theme.Space.sm) {
            StateIndicator(kind: indicator)
            Text(t)
                .font(Theme.TextStyle.cardTitle)
                .foregroundStyle(Color(Theme.ink))
            Spacer()
            Text("\(s.pearlId ?? s.projectName) · \(Theme.relative(s.updatedAt))")
                .font(Theme.TextStyle.caption)
                .monospacedDigit()
                .foregroundStyle(Color(Theme.muted))
        }
    }

    private func card<C: View>(isAttention: Bool, id: String? = nil, @ViewBuilder _ c: () -> C) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        return VStack(alignment: .leading, spacing: Theme.Space.md) { c() }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(id ?? "inbox.card")
            .padding(Theme.Space.lg)
            .padding(.leading, isAttention ? Theme.Space.xxs : 0)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background {
                ZStack {
                    shape.fill(Color(Theme.surface))
                    if isAttention { shape.fill(Color(Theme.amberWash)) }
                }
            }
            .overlay(alignment: .leading) {
                if isAttention {
                    Rectangle().fill(Color(Theme.amber)).frame(width: 3)
                }
            }
            .clipShape(shape)
            .overlay(shape.strokeBorder(Color(isAttention ? Theme.amberBorder : Theme.border), lineWidth: 1))
            .controlSize(.small)
    }
}

/// "What will happen" before `flow.close` goes out: every action is named with
/// its target, can be left out, and — since th-fe75ca — is shown next to what
/// it DESTROYS (branch, uncommitted files, the pearl by title). A live session
/// says so first: the engine kills it before anything else.
///
/// The decision and all of this copy are `SessionClose.decide`; this view only
/// lays it out. Force is never a checkbox here — it appears on the card only
/// after the engine has refused and said why.
struct CloseSessionSheet: View {
    let session: Session
    let handoff: Handoff?
    let confirm: (_ closePearl: Bool, _ removeWorktree: Bool) -> Void
    /// Set when an AppKit controller presented us (`presentSheet`): SwiftUI's
    /// environment dismiss does not end an NSViewController sheet reliably.
    var onDismiss: (() -> Void)?
    @Environment(\.dismiss) private var dismiss
    @State private var closePearl: Bool
    @State private var removeWorktree: Bool
    private let plan: SessionClose.Plan

    init(session: Session, handoff: Handoff?, onDismiss: (() -> Void)? = nil, confirm: @escaping (_ closePearl: Bool, _ removeWorktree: Bool) -> Void) {
        self.session = session
        self.handoff = handoff
        self.onDismiss = onDismiss
        self.confirm = confirm
        let plan = SessionClose.decide(session: session, handoff: handoff)
        self.plan = plan
        _closePearl = State(initialValue: plan.defaultClosePearl)
        _removeWorktree = State(initialValue: plan.defaultRemoveWorktree)
    }

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                Text(plan.title)
                    .font(Theme.TextStyle.panelTitle)
                    .foregroundStyle(Color(Theme.ink))
                Text("This finishes the session for good. It leaves the fleet; its scrollback stays until you quit.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let w = plan.liveWarning {
                Text(w)
                    .font(Theme.TextStyle.caption.weight(.medium))
                    .foregroundStyle(Color(Theme.danger))
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, Theme.Space.md)
                    .padding(.vertical, Theme.Space.sm)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color(Theme.dangerWash), in: cardShape)
                    .overlay(cardShape.strokeBorder(Color(Theme.danger).opacity(0.4), lineWidth: 1))
                    .accessibilityIdentifier("session.close.live")
            }
            VStack(alignment: .leading, spacing: Theme.Space.md) {
                if let label = plan.pearlLabel {
                    Toggle(isOn: $closePearl) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(label).font(Theme.mono(.callout)).foregroundStyle(Color(Theme.ink))
                            if let t = plan.pearlDetail {
                                Text(t).font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.muted)).lineLimit(2)
                            }
                        }
                    }
                    .toggleStyle(PresenceCheckboxToggleStyle())
                    .accessibilityIdentifier("inbox.close.pearl")
                } else if let note = plan.pearlNote {
                    Text(note).font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.faint))
                }
                if let label = plan.worktreeLabel {
                    Toggle(isOn: $removeWorktree) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(label).font(Theme.mono(.callout)).foregroundStyle(Color(Theme.ink))
                            if let b = plan.branchLabel {
                                Text(b).font(Theme.mono(.caption)).foregroundStyle(Color(Theme.muted))
                            }
                        }
                    }
                    .toggleStyle(PresenceCheckboxToggleStyle())
                    .accessibilityIdentifier("inbox.close.worktree")
                    Text(plan.worktreeNote)
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                    if let d = plan.dirtyLabel {
                        Text(d)
                            .font(Theme.TextStyle.caption.weight(.medium))
                            .foregroundStyle(Color(Theme.ink))
                            .accessibilityIdentifier("session.close.dirty")
                    }
                } else {
                    Text(plan.worktreeNote)
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.faint))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(Theme.Space.md)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(Theme.surface), in: cardShape)
            .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))

            HStack(spacing: Theme.Space.sm) {
                Spacer()
                Button("Cancel") { close() }
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
                    .accessibilityIdentifier("inbox.close.cancel")
                Button(plan.confirmTitle) { confirm(closePearl, removeWorktree); close() }
                    .buttonStyle(PresenceDestructiveButtonStyle())
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("inbox.close.confirm")
            }
            .padding(.top, Theme.Space.xxs)
        }
        .padding(Theme.Space.xl)
        .frame(width: 480)
        .background(Color(Theme.panelGround))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("inbox.close.sheet")
    }

    private func close() {
        if let onDismiss { onDismiss() } else { dismiss() }
    }
}

/// The engine refused a close started outside the Inbox (sidebar menu, Session
/// ▸ Close Out…): its reason verbatim, and force offered only now — never as a
/// checkbox armed before the reason existed. Nothing was touched.
struct CloseRefusedSheet: View {
    let session: Session
    let refusal: CloseRefusal
    let force: () -> Void
    let keep: () -> Void

    var body: some View {
        let boxShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text("Not closed · \(session.tabTitle)")
                .font(Theme.TextStyle.panelTitle)
                .foregroundStyle(Color(Theme.ink))
            Text(refusal.message)
                .font(Theme.mono(.caption))
                .foregroundStyle(Color(Theme.ink))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.dangerWash), in: boxShape)
                .overlay(boxShape.strokeBorder(Color(Theme.danger).opacity(0.4), lineWidth: 1))
                .accessibilityIdentifier("session.close.refusal")
            Text("Nothing was touched. Force removes the worktree and its branch anyway — the uncommitted work goes with it.")
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.muted))
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: Theme.Space.sm) {
                Spacer()
                Button("Keep it") { keep() }
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
                    .accessibilityIdentifier("session.close.keep")
                Button("Force close") { force() }
                    .buttonStyle(PresenceDestructiveButtonStyle())
                    .accessibilityIdentifier("session.close.force")
            }
        }
        .padding(Theme.Space.xl)
        .frame(width: 480)
        .background(Color(Theme.panelGround))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("session.close.refused.sheet")
    }
}

@MainActor
final class InboxWindowController: NSWindowController {
    init(app: AppController) {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 620, height: 580), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        w.title = "Inbox"
        w.backgroundColor = Theme.ground
        w.titlebarAppearsTransparent = true
        w.contentView = NSHostingView(rootView: InboxView(store: app.store, app: app))
        w.center()
        super.init(window: w)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }
}
