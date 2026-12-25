import SwiftUI

/// The amber "Allow this command?" card — inline on Home and in-stream on the
/// Session Chat tab. Allow (coral) and Deny (secondary) answer `flow.approve`
/// with haptic confirmation.
struct ApprovalCard: View {
    let session: FlowSession
    let client: FlowClient
    var compact = false

    var body: some View {
        if let attention = session.attention, attention.isPermission {
            VStack(alignment: .leading, spacing: FlowTheme.Space.sm + 2) {
                if !compact {
                    HStack(spacing: FlowTheme.Space.sm) {
                        StateIndicator(kind: .ask)
                        Text("Allow this command?")
                            .font(FlowTheme.TextStyle.cardTitle)
                            .foregroundStyle(FlowTheme.ink)
                    }
                }

                Text(attention.detail ?? "permission request")
                    .font(FlowTheme.monoBody)
                    .foregroundStyle(FlowTheme.ink)
                    .padding(compact ? FlowTheme.Space.sm + 2 : FlowTheme.Space.md)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.amberBorder, lineWidth: 1))

                HStack(spacing: FlowTheme.Space.sm) {
                    Button {
                        FlowHaptics.answer()
                        client.approve(session: session, decision: .allow)
                    } label: {
                        Text("Allow")
                    }
                    .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                    .accessibilityIdentifier("approval.allow")

                    Button {
                        FlowHaptics.answer()
                        client.approve(session: session, decision: .deny)
                    } label: {
                        Text("Deny")
                    }
                    .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                    .accessibilityIdentifier("approval.deny")
                }
            }
        }
    }
}
