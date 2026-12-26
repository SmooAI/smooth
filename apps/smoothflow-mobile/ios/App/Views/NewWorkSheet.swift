import SwiftUI

enum NewWorkMode: String, Identifiable, CaseIterable {
    case session = "Session"
    case project = "Project"
    var id: String { rawValue }
}

/// One-tap sheet to start a new session or create a new project without cluttering Home.
struct NewWorkSheet: View {
    @Environment(\.dismiss) private var dismiss
    let client: FlowClient
    @State private var mode: NewWorkMode
    @State private var prompt = ""
    @State private var kind: String?
    @State private var projectTitle = ""
    @State private var projectAbout = ""
    @State private var selectedRepoRoot: String?
    @State private var creating = false
    @State private var refusal: String?
    @FocusState private var promptFocused: Bool

    /// Start in the home folder.
    @State private var outside = false

    init(client: FlowClient, initialMode: NewWorkMode = .session, root: String? = nil) {
        self.client = client
        _mode = State(initialValue: initialMode)
        _selectedRepoRoot = State(initialValue: root)
    }

    private var store: FlowStore { client.store }
    /// The most recent folder first: it is the likely one.
    private var repos: [Folder] { client.board.board?.folders(withUnused: true) ?? [] }

    private var selectedKind: String {
        if let kind, store.harnesses.contains(where: { $0.name == kind }) { return kind }
        return store.defaultKind
    }

    private var activeRepoRoot: String? {
        if let selectedRepoRoot, repos.contains(where: { $0.root == selectedRepoRoot }) {
            return selectedRepoRoot
        }
        return repos.first?.root
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
                    if !repos.isEmpty {
                        Picker("What to start", selection: $mode) {
                            ForEach(NewWorkMode.allCases) { item in
                                Text(item.rawValue).tag(item)
                            }
                        }
                        .pickerStyle(.segmented)
                    }

                    if mode == .session {
                        sessionForm
                    } else {
                        projectForm
                    }

                    if let refusal {
                        FlowInlineError(message: refusal) { self.refusal = nil }
                    }
                }
                .padding(FlowTheme.Space.lg)
            }
            .background(FlowTheme.ground.ignoresSafeArea())
            .navigationTitle(mode == .session ? "New session" : "New project")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                        .foregroundStyle(FlowTheme.muted)
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .onAppear {
            if mode == .session { promptFocused = true }
        }
    }

    // MARK: - New Session

    private var sessionForm: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            if !store.harnesses.isEmpty {
                VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                    Text("Agent")
                        .font(FlowTheme.TextStyle.sectionHeader)
                        .foregroundStyle(FlowTheme.muted)
                        .textCase(.uppercase)
                    harnessPicker
                    if let note = selectedHarnessNote { note }
                }
            }

            if !repos.isEmpty {
                VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                    Text("Folder")
                        .font(FlowTheme.TextStyle.sectionHeader)
                        .foregroundStyle(FlowTheme.muted)
                        .textCase(.uppercase)
                    folderPicker
                }
            }

            VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                Text("Prompt")
                    .font(FlowTheme.TextStyle.sectionHeader)
                    .foregroundStyle(FlowTheme.muted)
                    .textCase(.uppercase)
                TextField(
                    "New session on \(store.daemon?.machineLabel ?? "your Mac")…",
                    text: $prompt,
                    axis: .vertical
                )
                .lineLimit(3 ... 6)
                .focused($promptFocused)
                .font(FlowTheme.TextStyle.body)
                .foregroundStyle(FlowTheme.ink)
                .padding(FlowTheme.Space.md)
                .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                .accessibilityIdentifier("sessions.new.field")
            }

            Button(action: submitSession) {
                Text("Start session")
            }
            .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
            .disabled(prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .accessibilityIdentifier("sessions.new.send")
        }
    }

    private var harnessPicker: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: FlowTheme.Space.sm) {
                ForEach(store.harnesses) { h in
                    let selected = h.name == selectedKind
                    Button { kind = h.name } label: {
                        Text(h.installed ? (h.isDegraded ? "\(h.displayName) · needs setup" : h.displayName) : "\(h.displayName) · not installed")
                            .font(FlowTheme.TextStyle.label)
                            .padding(.horizontal, FlowTheme.Space.md)
                            .padding(.vertical, FlowTheme.Space.xs + 2)
                            .foregroundStyle(selected ? FlowTheme.ground : (h.installed ? FlowTheme.ink : FlowTheme.faint))
                            .background(selected ? FlowTheme.ink : FlowTheme.surfaceElevated, in: Capsule())
                            .overlay(
                                Capsule().strokeBorder(
                                    selected ? FlowTheme.ink : (h.isDegraded ? FlowTheme.amberBorder : FlowTheme.border),
                                    lineWidth: 1
                                )
                            )
                            .frame(minHeight: FlowTheme.touchTarget)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!h.installed)
                    .accessibilityLabel(h.pickerLabel)
                    .accessibilityAddTraits(selected ? .isSelected : [])
                    .accessibilityIdentifier("sessions.new.kind.\(h.name)")
                }
            }
            .padding(.horizontal, FlowTheme.Space.lg)
        }
        .padding(.horizontal, -FlowTheme.Space.lg)
    }

    private var folderPicker: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: FlowTheme.Space.sm) {
                ForEach(repos) { folder in
                    folderChip(folder.name, id: folder.name, selected: !outside && folder.root == activeRepoRoot) {
                        outside = false
                        selectedRepoRoot = folder.root
                    }
                }
                folderChip("Home folder", id: "none", selected: outside) { outside = true }
            }
            .padding(.horizontal, FlowTheme.Space.lg)
        }
        .padding(.horizontal, -FlowTheme.Space.lg)
    }

    private func folderChip(_ name: String, id: String, selected: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(name)
                .font(FlowTheme.TextStyle.label)
                .padding(.horizontal, FlowTheme.Space.md)
                .padding(.vertical, FlowTheme.Space.xs + 2)
                .foregroundStyle(selected ? FlowTheme.ground : FlowTheme.ink)
                .background(selected ? FlowTheme.ink : FlowTheme.surfaceElevated, in: Capsule())
                .overlay(Capsule().strokeBorder(selected ? FlowTheme.ink : FlowTheme.border, lineWidth: 1))
                .frame(minHeight: FlowTheme.touchTarget)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("sessions.new.folder.\(id)")
    }

    private var selectedHarnessNote: AnyView? {
        guard let h = store.harnesses.first(where: { $0.name == selectedKind }), h.isDegraded, let health = h.health else { return nil }
        return AnyView(
            FlowSurfaceCard(tone: .attention, padding: FlowTheme.Space.md) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(health.reason ?? "\(h.displayName) needs setup on your Mac")
                        .font(FlowTheme.TextStyle.caption.weight(.medium))
                        .foregroundStyle(FlowTheme.amber)
                        .lineLimit(3)
                    if let fix = health.fix {
                        Text("On your Mac: \(fix)")
                            .font(FlowTheme.mono)
                            .foregroundStyle(FlowTheme.muted)
                            .textSelection(.enabled)
                    }
                }
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("sessions.new.kind.note")
        )
    }

    private func submitSession() {
        let trimmed = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        client.newSession(prompt: trimmed, kind: selectedKind, in: outside ? nil : activeRepoRoot)
        prompt = ""
        dismiss()
    }

    // MARK: - New Project

    private var projectForm: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            Text("An agent plans it, splits it into tasks, and asks when it needs a decision.")
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.muted)

            VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                Text("Project name")
                    .font(FlowTheme.TextStyle.sectionHeader)
                    .foregroundStyle(FlowTheme.muted)
                    .textCase(.uppercase)
                TextField("e.g. Faster login", text: $projectTitle)
                    .font(FlowTheme.TextStyle.body)
                    .foregroundStyle(FlowTheme.ink)
                    .padding(FlowTheme.Space.md)
                    .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                    .accessibilityIdentifier("project.new.title")
            }

            VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                Text("What should it achieve?")
                    .font(FlowTheme.TextStyle.sectionHeader)
                    .foregroundStyle(FlowTheme.muted)
                    .textCase(.uppercase)
                TextField("Describe the outcome or what done looks like…", text: $projectAbout, axis: .vertical)
                    .lineLimit(3 ... 6)
                    .font(FlowTheme.TextStyle.body)
                    .foregroundStyle(FlowTheme.ink)
                    .padding(FlowTheme.Space.md)
                    .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                    .accessibilityIdentifier("project.new.about")
            }

            if repos.count > 1 {
                VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                    Text("Folder")
                        .font(FlowTheme.TextStyle.sectionHeader)
                        .foregroundStyle(FlowTheme.muted)
                        .textCase(.uppercase)
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: FlowTheme.Space.sm) {
                            ForEach(repos) { repo in
                                let selected = repo.root == activeRepoRoot
                                Button { selectedRepoRoot = repo.root } label: {
                                    Text(repo.name)
                                        .font(FlowTheme.TextStyle.label)
                                        .padding(.horizontal, FlowTheme.Space.md)
                                        .frame(minHeight: FlowTheme.touchTarget)
                                        .foregroundStyle(selected ? FlowTheme.ground : FlowTheme.ink)
                                        .background(selected ? FlowTheme.ink : FlowTheme.surfaceElevated, in: Capsule())
                                        .overlay(Capsule().strokeBorder(selected ? FlowTheme.ink : FlowTheme.border, lineWidth: 1))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                }
            } else if let repo = repos.first {
                HStack(spacing: FlowTheme.Space.xs) {
                    Text("In")
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                    Text(repo.name)
                        .font(FlowTheme.TextStyle.caption.weight(.semibold))
                        .foregroundStyle(FlowTheme.ink)
                        .padding(.horizontal, FlowTheme.Space.sm)
                        .padding(.vertical, 3)
                        .background(FlowTheme.surfaceElevated, in: Capsule())
                }
            }

            Button(action: submitProject) {
                Text(creating ? "Creating…" : "Create project")
            }
            .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
            .disabled(projectTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || activeRepoRoot == nil || creating)
            .accessibilityIdentifier("project.new.create")
        }
    }

    private func submitProject() {
        let title = projectTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty, let root = activeRepoRoot, !creating else { return }
        creating = true
        refusal = nil
        Task {
            let result = await client.board.create(title, about: projectAbout.trimmingCharacters(in: .whitespacesAndNewlines), in: root)
            creating = false
            switch result {
            case .success:
                dismiss()
            case let .failure(err):
                refusal = err.text
            }
        }
    }
}
