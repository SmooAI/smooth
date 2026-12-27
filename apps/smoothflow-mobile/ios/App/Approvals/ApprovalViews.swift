import SwiftUI

/// "ivy wants to sign in to github.com". Yes is Face ID.
struct SignInQuestion: View {
    let approvals: Approvals
    let waiting: Approvals.Waiting
    @State private var chosen: String?
    @State private var problem: String?
    @State private var isBusy = false
    @State private var height: CGFloat = 320

    private var q: PhoneApproval.Question { waiting.question }
    private var picked: PhoneApproval.Question.Choice? { q.choices.first { $0.id == chosen } ?? q.choices.first }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
                HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                    StateIndicator(kind: .ask)
                    Text("\(q.agent) wants to sign in to \(q.site)")
                        .font(FlowTheme.TextStyle.heroTitle)
                        .foregroundStyle(FlowTheme.ink)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("signin.title")
                }
                if q.choices.count > 1 {
                    VStack(spacing: 0) {
                        ForEach(q.choices) { c in
                            Button { chosen = c.id } label: {
                                HStack(spacing: FlowTheme.Space.md) {
                                    Image(systemName: picked == c ? "largecircle.fill.circle" : "circle").foregroundStyle(picked == c ? FlowTheme.ink : FlowTheme.faint)
                                    VStack(alignment: .leading, spacing: 1) {
                                        Text(c.username.isEmpty ? c.title : c.username).foregroundStyle(FlowTheme.ink)
                                        Text(c.title).font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.muted)
                                    }
                                    Spacer(minLength: 0)
                                }
                                .frame(minHeight: FlowTheme.touchTarget)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityAddTraits(picked == c ? .isSelected : [])
                        }
                    }
                }
                Text(detail)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                    .fixedSize(horizontal: false, vertical: true)
                if let problem {
                    Text(problem)
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.danger)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("signin.problem")
                }
                VStack(spacing: FlowTheme.Space.sm) {
                    Button(isBusy ? "Signing in…" : "Sign in with \(ChipKey.name)") {
                        guard let picked else { return }
                        answer { await approvals.yes(waiting, picked) }
                    }
                    .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                    .accessibilityIdentifier("signin.yes")
                    Button("Don't allow") { answer { await approvals.no(waiting) } }
                        .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                        .accessibilityIdentifier("signin.no")
                }
                .disabled(isBusy)
            }
            .padding(FlowTheme.Space.xl)
            .onGeometryChange(for: CGFloat.self, of: \.size.height) { height = $0 }
        }
        .scrollBounceBehavior(.basedOnSize)
        .background(FlowTheme.ground.ignoresSafeArea())
        .presentationDetents([.height(height)])
        .presentationDragIndicator(.visible)
    }

    private var detail: String {
        let who = picked.map { $0.username.isEmpty ? $0.title : $0.username } ?? ""
        let frame = q.around.map { " The sign-in form is inside a page of \($0)." } ?? ""
        return "\(q.choices.count > 1 ? "" : "As \(who). ")It won't see the password, but it will be signed in as you. Lasts an hour.\(frame)"
    }

    private func answer(_ what: @escaping @MainActor () async -> String?) {
        isBusy = true
        problem = nil
        FlowHaptics.answer()
        Task {
            problem = await what()
            isBusy = false
        }
    }
}

/// After the code on the Mac was scanned.
struct ConnectApprovals: View {
    @Environment(FlowEnvironment.self) private var env
    @Environment(\.dismiss) private var dismiss
    let approvals: Approvals
    let link: PhoneApproval.Link
    let isConnected: Bool
    @State private var problem: String?
    @State private var isSent = false
    @State private var isBusy = false
    @State private var height: CGFloat = 320

    var body: some View {
        ScrollView {
            content.onGeometryChange(for: CGFloat.self, of: \.size.height) { height = $0 }
        }
        .scrollBounceBehavior(.basedOnSize)
        .background(FlowTheme.ground.ignoresSafeArea())
        .presentationDetents([.height(height)])
        .presentationDragIndicator(.visible)
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
            Text(isIn ? "You can approve from here now" : "Approve sign-ins with \(ChipKey.name)")
                .font(FlowTheme.TextStyle.heroTitle)
                .foregroundStyle(FlowTheme.ink)
                .accessibilityIdentifier("approvals.title")
            Text(text)
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.muted)
                .fixedSize(horizontal: false, vertical: true)
            if let problem {
                Text(problem).font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.danger).fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("approvals.problem")
            }
            if isIn {
                Button("Done") { dismiss() }.buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                    .accessibilityIdentifier("approvals.done")
            } else if isSent {
                HStack(spacing: FlowTheme.Space.sm) {
                    AuroraSpinner()
                    Text("Waiting for your finger on \(link.name)…").font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.ink)
                }
            } else {
                Button(isBusy ? "Connecting…" : "Connect") {
                    isBusy = true
                    Task {
                        problem = await approvals.connect(link, phone: env.settings.deviceId)
                        isSent = problem == nil
                        isBusy = false
                    }
                }
                .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                .disabled(isBusy || !isConnected)
                .accessibilityIdentifier("approvals.connect")
            }
        }
        .padding(FlowTheme.Space.xl)
        .padding(.top, FlowTheme.Space.md)
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var isIn: Bool { isSent && approvals.mac?.isIn == true }
    private var text: String {
        if isIn { return "When an agent on \(link.name) needs one of your logins, SmoothFlow asks you here too. The first answer counts, here or on the Mac." }
        if isSent { return "\(link.name) asks for Touch ID now, so that only you can let a phone in." }
        if !isConnected { return "Pair this phone with \(link.name) first, then scan the code again." }
        return "\(link.name) will ask this phone when an agent needs one of your logins. Your passwords stay on the Mac."
    }
}

/// In Connect: whether this phone approves, and for which Mac.
struct ApprovalsCard: View {
    let approvals: Approvals

    var body: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            Text("Approve sign-ins")
                .font(FlowTheme.TextStyle.sectionHeader)
                .foregroundStyle(FlowTheme.muted)
                .textCase(.uppercase)
            FlowSurfaceCard {
                VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                    if let mac = approvals.mac {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(mac.isIn ? "On for \(mac.name)" : "Waiting for \(mac.name)")
                                    .font(FlowTheme.TextStyle.cardTitle).foregroundStyle(FlowTheme.ink)
                                    .accessibilityIdentifier("approvals.state")
                                Text(approvals.problem ?? (mac.isIn ? "With \(ChipKey.name), while SmoothFlow is open." : "It needs your finger there once."))
                                    .font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.muted)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            Spacer()
                            Button("Turn off") { Task { await approvals.forget() } }.buttonStyle(FlowSecondaryButtonStyle())
                                .accessibilityIdentifier("approvals.off")
                        }
                    } else {
                        Text("Let agents sign in with your logins, approved by \(ChipKey.name) on this phone.")
                            .font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.ink)
                            .fixedSize(horizontal: false, vertical: true)
                        Text("On your Mac: Settings, Vault, Open the vault, Connect a phone.")
                            .font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.muted)
                    }
                }
            }
        }
        .task { await approvals.read() }
    }
}
