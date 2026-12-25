import SwiftUI

/// Big Smooth's exclusive teal → blue presence gradient. Never used anywhere else.
private var bigSmoothGradient: LinearGradient {
    LinearGradient(
        colors: [FlowTheme.teal, FlowTheme.blue],
        startPoint: .topLeading,
        endPoint: .bottomTrailing
    )
}

/// The Big Smooth dot on Home: always one tap away, idle with zero redraws.
struct BigSmoothDot: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            ZStack {
                Circle()
                    .fill(bigSmoothGradient)
                Circle()
                    .strokeBorder(
                        LinearGradient(
                            colors: [Color.white.opacity(0.45), Color.white.opacity(0.08)],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 1.25
                    )
                // Subtle inner specular highlight that gives the dot physical presence.
                Circle()
                    .fill(
                        RadialGradient(
                            colors: [Color.white.opacity(0.32), Color.clear],
                            center: .init(x: 0.32, y: 0.28),
                            startRadius: 1,
                            endRadius: 22
                        )
                    )
            }
            .frame(width: 52, height: 52)
            .shadow(color: FlowTheme.blue.opacity(0.32), radius: 10, y: 4)
        }
        .buttonStyle(BigSmoothDotButtonStyle(reduceMotion: reduceMotion))
        .accessibilityLabel("Ask Big Smooth")
        .accessibilityHint("Opens your assistant above all projects")
        .accessibilityIdentifier("bigsmooth.dot")
    }
}

/// Compact toolbar form of the Big Smooth dot for pushed screens, with a full 44 pt tap target.
struct BigSmoothCompactDot: View {
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            ZStack {
                Circle()
                    .fill(bigSmoothGradient)
                Circle()
                    .strokeBorder(Color.white.opacity(0.32), lineWidth: 1)
                Circle()
                    .fill(
                        RadialGradient(
                            colors: [Color.white.opacity(0.30), Color.clear],
                            center: .init(x: 0.32, y: 0.28),
                            startRadius: 0.5,
                            endRadius: 12
                        )
                    )
            }
            .frame(width: 24, height: 24)
            .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Ask Big Smooth")
        .accessibilityHint("Opens your assistant above all projects")
        .accessibilityIdentifier("bigsmooth.dot.toolbar")
    }
}

private struct BigSmoothDotButtonStyle: ButtonStyle {
    let reduceMotion: Bool

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.92 : 1)
            .animation(FlowTheme.transition(reduceMotion: reduceMotion), value: configuration.isPressed)
    }
}

/// The sheet opened by Big Smooth's dot. Takes a single `onSend` closure to wire up replies.
struct BigSmoothSheet: View {
    @Environment(\.dismiss) private var dismiss
    var onSend: (String) -> Void

    @State private var input = ""
    @State private var sent: [SentPrompt] = []
    @FocusState private var fieldFocused: Bool

    private struct SentPrompt: Identifiable {
        let id = UUID()
        let text: String
        let at: Date
    }

    private let suggestions = [
        "What is everybody doing?",
        "Who needs me right now?",
        "Start a new project…",
        "What finished today?",
    ]

    private var trimmedInput: String {
        input.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            FlowHairline()
            ScrollView {
                VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                    if sent.isEmpty {
                        emptyPromptView
                    } else {
                        ForEach(sent) { item in
                            HStack {
                                Spacer(minLength: 48)
                                VStack(alignment: .trailing, spacing: 4) {
                                    Text(item.text)
                                        .font(FlowTheme.TextStyle.callout)
                                        .foregroundStyle(FlowTheme.ink)
                                        .padding(.horizontal, FlowTheme.Space.md)
                                        .padding(.vertical, FlowTheme.Space.sm + 2)
                                        .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                                        .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                                    Text(item.at.clockLabel)
                                        .font(FlowTheme.TextStyle.micro)
                                        .foregroundStyle(FlowTheme.faint)
                                }
                            }
                        }

                        HStack(alignment: .top, spacing: FlowTheme.Space.sm) {
                            Circle()
                                .fill(bigSmoothGradient)
                                .frame(width: 10, height: 10)
                                .padding(.top, 5)
                                .accessibilityHidden(true)
                            Text("Sent. Big Smooth will answer here once connected.")
                                .font(FlowTheme.TextStyle.caption)
                                .foregroundStyle(FlowTheme.muted)
                        }
                        .padding(.top, FlowTheme.Space.xs)
                    }
                }
                .padding(FlowTheme.Space.lg)
            }
            FlowHairline()
            composer
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .onAppear { fieldFocused = true }
    }

    private var header: some View {
        HStack(spacing: FlowTheme.Space.md) {
            ZStack {
                Circle().fill(bigSmoothGradient)
                Circle().strokeBorder(Color.white.opacity(0.32), lineWidth: 1)
            }
            .frame(width: 28, height: 28)
            .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 1) {
                Text("Big Smooth")
                    .font(FlowTheme.TextStyle.sectionTitle)
                    .foregroundStyle(FlowTheme.ink)
                Text("Above all your projects")
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.muted)
            }

            Spacer()

            Button { dismiss() } label: {
                Image(systemName: "xmark")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(FlowTheme.muted)
                    .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Close")
            .accessibilityIdentifier("bigsmooth.close")
        }
        .padding(.leading, FlowTheme.Space.lg)
        .padding(.trailing, FlowTheme.Space.sm)
        .padding(.vertical, FlowTheme.Space.sm)
    }

    private var emptyPromptView: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            Text("Ask for a status check, start something new, or point an agent at a problem.")
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.muted)

            VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                ForEach(suggestions, id: \.self) { prompt in
                    Button {
                        if prompt.hasSuffix("…") {
                            input = String(prompt.dropLast()) + " "
                            fieldFocused = true
                        } else {
                            send(prompt)
                        }
                    } label: {
                        HStack {
                            Text(prompt)
                                .font(FlowTheme.TextStyle.callout)
                                .foregroundStyle(FlowTheme.ink)
                            Spacer()
                            Image(systemName: "arrow.up.right")
                                .font(.caption)
                                .foregroundStyle(FlowTheme.faint)
                                .accessibilityHidden(true)
                        }
                        .padding(.horizontal, FlowTheme.Space.md)
                        .frame(minHeight: FlowTheme.touchTarget)
                        .background(FlowTheme.surface, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    private var composer: some View {
        HStack(alignment: .bottom, spacing: FlowTheme.Space.sm) {
            TextField("Ask Big Smooth…", text: $input, axis: .vertical)
                .lineLimit(1 ... 4)
                .focused($fieldFocused)
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.ink)
                .padding(.horizontal, FlowTheme.Space.md)
                .padding(.vertical, FlowTheme.Space.sm + 2)
                .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                .submitLabel(.send)
                .onSubmit { send(input) }
                .accessibilityIdentifier("bigsmooth.field")

            Button { send(input) } label: {
                Image(systemName: "arrow.up")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(trimmedInput.isEmpty ? FlowTheme.faint : Color.white)
                    .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                    .background {
                        if trimmedInput.isEmpty {
                            RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
                                .fill(FlowTheme.surfaceElevated)
                        } else {
                            RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
                                .fill(bigSmoothGradient)
                        }
                    }
            }
            .buttonStyle(.plain)
            .disabled(trimmedInput.isEmpty)
            .accessibilityLabel("Send to Big Smooth")
            .accessibilityIdentifier("bigsmooth.send")
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.vertical, FlowTheme.Space.sm + 2)
        .background(FlowTheme.panelGround)
    }

    private func send(_ text: String) {
        let cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return }
        sent.append(SentPrompt(text: cleaned, at: Date()))
        input = ""
        onSend(cleaned)
    }
}

#Preview("Big Smooth (Dark)") {
    BigSmoothSheet(onSend: { _ in })
        .preferredColorScheme(.dark)
}

#Preview("Big Smooth (Light)") {
    BigSmoothSheet(onSend: { _ in })
        .preferredColorScheme(.light)
}
