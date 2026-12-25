import SwiftUI

/// Right rail: the focused session's pearl + handoff packet
/// (`GET /api/flow/sessions/{id}/handoff`).
struct PearlRail: View {
    @ObservedObject var store: FlowStore
    @ObservedObject var app: AppController

    var body: some View {
        ScrollView {
            if let s = store.focused {
                content(s, app.handoffs[s.id])
            } else {
                Text("No session focused")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(Theme.Space.lg)
            }
        }
        .frame(minWidth: Theme.Chrome.railMinWidth)
        .background(Color(Theme.panelGround))
        .task(id: store.focusedId) { if let id = store.focusedId { await app.loadHandoff(for: id) } }
    }

    @ViewBuilder
    private func content(_ s: Session, _ h: Handoff?) -> some View {
        VStack(alignment: .leading, spacing: Theme.Space.lg) {
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                HStack(alignment: .top, spacing: Theme.Space.sm) {
                    StateDot(session: s)
                        .padding(.top, 4)
                    Text(s.titlePinned ? s.tabTitle : (h?.pearl?.title).map(WorkName.of) ?? s.tabTitle)
                        .font(Theme.TextStyle.panelTitle)
                        .foregroundStyle(Color(Theme.ink))
                        .fixedSize(horizontal: false, vertical: true)
                }
                Text(s.pearlId.map { "Pearl \($0)" } ?? "No pearl")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                    .textSelection(.enabled)
                if h?.pearl != nil {
                    HStack(spacing: Theme.Space.xs) {
                        if let st = h?.pearl?.status { chip(st) }
                        if let p = h?.pearl?.priority { chip("P\(p)") }
                        ForEach(h?.pearl?.labels ?? [], id: \.self) { chip($0) }
                    }
                    .padding(.top, 2)
                }
            }

            section("HANDOFF PACKET") {
                mono("worktree", h?.handoff?.worktree ?? s.worktree)
                mono("branch", h?.handoff?.branch ?? s.branch ?? "")
                if let head = h?.handoff?.head {
                    mono("HEAD", head + ((h?.handoff?.dirty?.count).map { $0 > 0 ? " (+\($0) dirty)" : "" } ?? ""))
                }
                mono("session", "\(s.kind) \(s.agentSessionId?.prefix(4) ?? "")" + (s.agentSessionId != nil ? "… (resumable)" : ""))
                if let next = h?.handoff?.next { mono("next", next) }
            }

            if let cps = h?.checkpoints, !cps.isEmpty {
                section("CHECKPOINTS") {
                    ForEach(cps) { c in
                        HStack(alignment: .top, spacing: Theme.Space.sm) {
                            Text(String(c.at.suffix(8).prefix(5)))
                                .font(Theme.mono(.caption))
                                .foregroundStyle(Color(Theme.faint))
                            Text(c.note + (c.auto == true ? " (auto)" : ""))
                                .font(Theme.TextStyle.caption)
                                .foregroundStyle(Color(Theme.ink))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
            }

            if let blocks = h?.blocks, !blocks.isEmpty {
                section("BLOCKS") {
                    Text(blocks.joined(separator: " · "))
                        .font(Theme.mono(.caption))
                        .foregroundStyle(Color(Theme.ink))
                }
            }

            if let pr = h?.pr, let n = pr.number {
                section("PR") {
                    HStack(spacing: Theme.Space.sm) {
                        Text("#\(n)")
                            .font(Theme.mono(.caption))
                            .foregroundStyle(Color(Theme.ink))
                        if let ci = pr.ci { chip("CI \(ci)") }
                        Spacer()
                        if let u = pr.url, let url = URL(string: u) {
                            Link("Open PR", destination: url)
                                .font(Theme.TextStyle.label)
                                .foregroundStyle(Color(Theme.ink))
                        }
                    }
                }
            }

            HStack(spacing: Theme.Space.sm) {
                Button("Checkpoint") { app.runTh(["pearls", "checkpoint", s.pearlId ?? ""], in: s.worktree) }.disabled(s.pearlId == nil)
                Button("Hand off") { app.runTh(["pearls", "prime", s.pearlId ?? ""], in: s.worktree) }.disabled(s.pearlId == nil)
                Button("Close") { app.runTh(["pearls", "close", s.pearlId ?? ""], in: s.worktree) }.disabled(s.pearlId == nil)
            }
            .buttonStyle(PresenceSecondaryButtonStyle())
            .controlSize(.small)

            if let msg = app.thOutput, !msg.isEmpty {
                Text(msg)
                    .font(Theme.mono(.caption))
                    .foregroundStyle(Color(Theme.muted))
                    .textSelection(.enabled)
                    .padding(Theme.Space.sm)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color(Theme.fieldGround), in: RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous).strokeBorder(Color(Theme.border), lineWidth: 1))
            }
        }
        .padding(Theme.Space.lg)
    }

    private func section<C: View>(_ title: String, @ViewBuilder _ c: () -> C) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        return VStack(alignment: .leading, spacing: Theme.Space.xs) {
            Text(title)
                .font(Theme.TextStyle.sectionHeader)
                .tracking(0.7)
                .foregroundStyle(Color(Theme.faint))
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                c()
            }
            .padding(Theme.Space.md)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(Theme.surface), in: shape)
            .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
        }
    }

    private func mono(_ k: String, _ v: String) -> some View {
        HStack(alignment: .top, spacing: Theme.Space.sm) {
            Text(k)
                .font(Theme.TextStyle.micro)
                .foregroundStyle(Color(Theme.faint))
                .frame(width: 58, alignment: .trailing)
            Text(v)
                .font(Theme.mono(.caption))
                .foregroundStyle(Color(Theme.ink))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func chip(_ t: String) -> some View {
        Text(t)
            .font(Theme.TextStyle.micro.weight(.medium))
            .foregroundStyle(Color(Theme.muted))
            .padding(.horizontal, Theme.Space.sm)
            .padding(.vertical, 2)
            .background(Color(Theme.surfaceElevated), in: Capsule())
            .overlay(Capsule().strokeBorder(Color(Theme.border), lineWidth: 1))
    }
}
