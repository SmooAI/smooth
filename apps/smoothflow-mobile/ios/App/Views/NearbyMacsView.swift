import SwiftUI

/// Plain value for a Mac discovered on the local network.
struct NearbyMac: Identifiable, Equatable, Sendable {
    var id: String
    var name: String
}

/// Plain UI state for finding and confirming a nearby Mac; driven by the caller's closures.
enum NearbyMacsState: Equatable, Sendable {
    case idle
    case searching([NearbyMac])
    case confirming(mac: NearbyMac, code: String)
    case failed(String)
}

/// Shown above "Scan the code" in Setup and Connect. Explains local network access
/// before the search starts, lists Macs for one-tap pairing, and shows the big
/// short confirmation number while waiting for Allow on the Mac.
struct NearbyMacsCard: View {
    let state: NearbyMacsState
    var onStartSearch: () -> Void
    var onPick: (NearbyMac) -> Void
    var onCancel: () -> Void
    var onRetry: () -> Void

    var body: some View {
        FlowSurfaceCard {
            VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                HStack(spacing: FlowTheme.Space.sm) {
                    Text("Macs nearby")
                        .font(FlowTheme.TextStyle.cardTitle)
                        .foregroundStyle(FlowTheme.ink)
                    Spacer()
                    if case .searching = state {
                        AuroraSpinner()
                    }
                }

                switch state {
                case .idle:
                    Text("SmoothFlow looks on your local network so you can tap your Mac to connect. iOS will ask for permission first.")
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.muted)
                        .fixedSize(horizontal: false, vertical: true)

                    Button("Find my Mac", action: onStartSearch)
                        .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                        .accessibilityIdentifier("nearby.search")

                case let .searching(macs):
                    if macs.isEmpty {
                        Text("On your Mac, open SmoothFlow, then Settings, Phones, and leave it open. Your Mac shows up here.")
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.muted)
                            .accessibilityIdentifier("nearby.empty")
                    } else {
                        VStack(spacing: FlowTheme.Space.xs) {
                            ForEach(macs) { mac in
                                Button { onPick(mac) } label: {
                                    HStack(spacing: FlowTheme.Space.md) {
                                        Image(systemName: "laptopcomputer")
                                            .font(.body)
                                            .foregroundStyle(FlowTheme.ink)
                                        Text(mac.name)
                                            .font(FlowTheme.TextStyle.cardTitle)
                                            .foregroundStyle(FlowTheme.ink)
                                        Spacer()
                                        Image(systemName: "chevron.right")
                                            .font(.caption.weight(.semibold))
                                            .foregroundStyle(FlowTheme.faint)
                                    }
                                    .padding(.horizontal, FlowTheme.Space.md)
                                    .frame(minHeight: FlowTheme.touchTarget)
                                    .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                                }
                                .buttonStyle(.plain)
                                .accessibilityIdentifier("nearby.mac.\(mac.id)")
                            }
                        }
                        Text("On your Mac, open Settings, Phones.")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.faint)
                    }

                case let .confirming(mac, code):
                    VStack(spacing: FlowTheme.Space.md) {
                        Text(code)
                            .font(.system(.largeTitle, design: .monospaced).weight(.bold))
                            .kerning(4)
                            .foregroundStyle(FlowTheme.ink)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, FlowTheme.Space.md)
                            .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                            .accessibilityLabel("Confirmation code \(code)")
                            .accessibilityIdentifier("nearby.code")

                        Text("Check that \(mac.name) shows the same number, then click Allow there.")
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.muted)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)

                        Button("Cancel", action: onCancel)
                            .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                            .accessibilityIdentifier("nearby.cancel")
                    }

                case let .failed(reason):
                    Text(reason)
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.ink)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("nearby.error")

                    Button("Try again", action: onRetry)
                        .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                        .accessibilityIdentifier("nearby.retry")
                }
            }
        }
    }
}

#Preview("Nearby — Confirming") {
    VStack(spacing: 16) {
        NearbyMacsCard(state: .searching([NearbyMac(id: "1", name: "studio")]), onStartSearch: {}, onPick: { _ in }, onCancel: {}, onRetry: {})
        NearbyMacsCard(state: .confirming(mac: NearbyMac(id: "1", name: "studio"), code: "482 910"), onStartSearch: {}, onPick: { _ in }, onCancel: {}, onRetry: {})
    }
    .padding()
    .background(FlowTheme.ground)
    .preferredColorScheme(.dark)
}
