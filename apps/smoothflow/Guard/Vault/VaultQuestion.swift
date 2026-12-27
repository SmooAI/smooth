import SwiftUI

/// The vault's question in the panel at the top right. Yes is a finger on the sensor.
struct VaultQuestionView: View {
    let keeper: VaultKeeper
    let q: VaultKeeper.Question
    @State private var chosen: VaultSummary?
    @State private var isWaiting = false
    @State private var problem: String?

    private var site: String { VaultOrigin.shown(q.origin) }

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            HStack(alignment: .top, spacing: Theme.Space.sm) {
                StateIndicator(kind: .ask, size: 14).padding(.top, 3)
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(q.agent) wants to sign in to \(site)")
                        .font(Theme.TextStyle.cardTitle)
                        .foregroundStyle(Color(Theme.ink))
                        .fixedSize(horizontal: false, vertical: true)
                    Text(detail)
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            if case let .fill(logins) = q.kind, logins.count > 1 {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(logins) { l in
                        Button { chosen = l } label: {
                            HStack(spacing: Theme.Space.sm) {
                                Image(systemName: picked == l ? "largecircle.fill.circle" : "circle").foregroundStyle(Color(picked == l ? Theme.ink : Theme.faint))
                                Text(l.username.isEmpty ? l.title : l.username).foregroundStyle(Color(Theme.ink))
                                Text(l.title).foregroundStyle(Color(Theme.muted))
                                Spacer()
                            }
                            .font(Theme.TextStyle.body)
                            .padding(.vertical, 3)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(picked == l ? .isSelected : [])
                    }
                }
            }
            if let problem {
                Text(problem).font(Theme.TextStyle.callout).foregroundStyle(Color(Theme.danger)).fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: Theme.Space.sm) {
                switch q.kind {
                case .fill:
                    Button(isWaiting ? "Touch the sensor…" : "Sign in with Touch ID", action: approve).buttonStyle(PresencePrimaryButtonStyle()).disabled(isWaiting)
                        .accessibilityIdentifier("vault.approve")
                case let .browser(key):
                    Button("Connect this browser") {
                        keeper.connecting = key
                        keeper.openWindow()
                    }
                    .buttonStyle(PresencePrimaryButtonStyle())
                    .accessibilityIdentifier("vault.connect")
                }
                Button("Don't allow") { keeper.refuse(q) }.buttonStyle(PresenceSecondaryButtonStyle())
                    .accessibilityIdentifier("vault.refuse")
            }
        }
        .frame(width: 400, alignment: .leading)
    }

    private var picked: VaultSummary? {
        guard case let .fill(logins) = q.kind else { return nil }
        return chosen.flatMap { logins.contains($0) ? $0 : nil } ?? logins.first
    }

    private var detail: String {
        switch q.kind {
        case .fill:
            let who = picked.map { $0.username.isEmpty ? $0.title : $0.username } ?? ""
            let frame = q.around.map { " The sign-in form is inside a page of \(VaultOrigin.shown($0))." } ?? ""
            return "As \(who). It won't see the password, but it will be signed in as you. Lasts an hour.\(frame)"
        case .browser:
            return "First connect this browser to your vault. You only do this once."
        }
    }

    private func approve() {
        guard let login = picked else { return }
        isWaiting = true
        problem = nil
        Task.detached {
            let why: String?
            do { try keeper.approve(q, login); why = nil } catch { why = error.localizedDescription }
            await MainActor.run { isWaiting = false; problem = why }
        }
    }
}
