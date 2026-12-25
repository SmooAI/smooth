import AppKit
import SwiftUI

/// The kind picker every sheet shares (th-0f6126): the engine's harness list
/// (`flow.hello` / `flow.harnesses`) in the user's order, hidden ones already
/// gone, a missing binary shown disabled with the engine's reason, and Shell
/// last. Never a hard-coded kind.
struct HarnessPicker: View {
    @ObservedObject var store: FlowStore
    @Binding var kind: String
    var includeShell = true

    var body: some View {
        Picker("Kind", selection: $kind) {
            ForEach(store.harnesses) { h in
                Text(h.pickerLabel).tag(h.name).selectionDisabled(!h.installed)
            }
            if includeShell { Text("Shell").tag("shell") }
        }
        .pickerStyle(.menu)
    }

    /// The first launchable harness (or shell) — what a fresh sheet selects.
    static func defaultKind(_ store: FlowStore, includeShell: Bool = true) -> String {
        store.harnesses.first { $0.installed }?.name ?? (includeShell ? "shell" : store.harnesses.first?.name ?? "claude")
    }
}

/// The doctor's one fix command under a harness picker, copyable (th-51bf88).
/// SmoothFlow never runs it: installing, signing in or trusting hooks is the
/// user's call.
struct HarnessFixLine: View {
    let fix: String
    @State private var copied = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous)
        HStack(spacing: Theme.Space.sm) {
            Text(fix)
                .font(Theme.mono(.caption))
                .foregroundStyle(Color(Theme.ink))
                .textSelection(.enabled)
                .lineLimit(2)
                .truncationMode(.middle)
            Spacer(minLength: Theme.Space.xs)
            Button(copied ? "Copied" : "Copy") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(fix, forType: .string)
                copied = true
            }
            .buttonStyle(PresenceSecondaryButtonStyle())
            .controlSize(.small)
            .accessibilityIdentifier("harness-fix-copy")
        }
        .padding(.horizontal, Theme.Space.sm + 2)
        .padding(.vertical, Theme.Space.xs)
        .background(Color(Theme.fieldGround), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
        .accessibilityIdentifier("harness-fix")
        .onChange(of: fix) { _, _ in copied = false }
    }
}

private struct SheetTextField: ViewModifier {
    var focused: Bool
    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        content
            .textFieldStyle(.plain)
            .foregroundStyle(Color(Theme.ink))
            .padding(.horizontal, Theme.Space.md)
            .padding(.vertical, Theme.Space.sm)
            .background(Color(Theme.fieldGround), in: shape)
            .overlay(shape.strokeBorder(Color(focused ? Theme.borderFocused : Theme.borderStrong), lineWidth: 1))
    }
}

/// Where the session runs (th-145e6b): type to search every git checkout
/// under `~` (the daemon's index, `GET /api/flow/repos`), type or paste a
/// path, or Browse… for any folder. ↑/↓ move through the matches, Return
/// picks. Picking re-infers the pearl, branch and title for that directory.
struct DirectoryField: View {
    @ObservedObject var app: AppController
    @Binding var chosen: String
    /// The directory in effect before anything is picked (the inferred one).
    var current: String
    var onPick: (String) -> Void

    @State private var query = ""
    @State private var results = RepoList()
    @State private var highlighted = 0
    @FocusState private var focused: Bool

    private var effective: String { chosen.isEmpty ? current : chosen }

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            HStack(spacing: Theme.Space.sm) {
                Image(systemName: "folder")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .frame(width: 16)
                TextField(effective.isEmpty ? "Directory — type to search your repos" : DirectoryPicking.abbreviate(effective), text: $query)
                    .font(Theme.mono(.callout))
                    .focused($focused)
                    .modifier(SheetTextField(focused: focused))
                    .onSubmit(pickHighlighted)
                    .onKeyPress(.downArrow) { highlighted = DirectoryPicking.moved(highlighted, by: 1, count: results.repos.count); return .handled }
                    .onKeyPress(.upArrow) { highlighted = DirectoryPicking.moved(highlighted, by: -1, count: results.repos.count); return .handled }
                    .onKeyPress(.escape) {
                        guard !query.isEmpty else { return .ignored }
                        query = ""
                        return .handled
                    }
                    .accessibilityIdentifier("newsession.directory")
                Button("Browse…", action: browse)
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .accessibilityIdentifier("newsession.directory.browse")
            }
            if focused || !query.isEmpty { matches }
        }
        .task(id: query) {
            // A short debounce: the index answers in milliseconds, typing is faster.
            try? await Task.sleep(for: .milliseconds(90))
            guard !Task.isCancelled else { return }
            results = await app.searchRepos(query)
            highlighted = 0
        }
    }

    @ViewBuilder private var matches: some View {
        let boxShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        let rowShape = RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous)
        VStack(alignment: .leading, spacing: 2) {
            ForEach(Array(results.repos.prefix(8).enumerated()), id: \.element.id) { i, repo in
                Button { pick(repo.path) } label: {
                    HStack(spacing: Theme.Space.sm) {
                        Text(repo.name)
                            .font(Theme.TextStyle.body.weight(.medium))
                            .foregroundStyle(Color(Theme.ink))
                        if let b = repo.branch {
                            Text(b)
                                .font(Theme.mono(.caption))
                                .foregroundStyle(Color(Theme.muted))
                        }
                        Spacer()
                        Text(repo.shortPath)
                            .font(Theme.mono(.caption))
                            .foregroundStyle(Color(Theme.faint))
                            .lineLimit(1)
                            .truncationMode(.head)
                    }
                    .padding(.horizontal, Theme.Space.sm)
                    .padding(.vertical, Theme.Space.xs)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(i == highlighted ? Color(Theme.selection) : .clear, in: rowShape)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("newsession.directory.match.\(repo.name)")
            }
            if results.repos.isEmpty {
                Text(emptyNote)
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.faint))
                    .padding(.horizontal, Theme.Space.sm)
                    .padding(.vertical, Theme.Space.xs)
            } else if results.scanning {
                Text("indexing ~ — more may appear")
                    .font(Theme.TextStyle.micro)
                    .foregroundStyle(Color(Theme.faint))
                    .padding(.horizontal, Theme.Space.sm)
            }
        }
        .padding(Theme.Space.xs)
        .background(Color(Theme.surface), in: boxShape)
        .overlay(boxShape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }

    private var emptyNote: String {
        if DirectoryPicking.expandedPath(query) != nil { return "Return to use this path" }
        if results.scanning || !results.indexed { return "indexing your repos under ~…" }
        return "no repo matches — Browse… for any folder"
    }

    private func pickHighlighted() {
        if let path = DirectoryPicking.expandedPath(query) {
            pick(path)
        } else if results.repos.indices.contains(highlighted) {
            pick(results.repos[highlighted].path)
        }
    }

    private func pick(_ path: String) {
        chosen = path
        query = ""
        focused = false
        onPick(path)
    }

    private func browse() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = true
        panel.prompt = "Use Folder"
        if !effective.isEmpty { panel.directoryURL = URL(fileURLWithPath: effective) }
        if panel.runModal() == .OK, let url = panel.url { pick(url.path) }
    }
}

/// "On another machine" (SMOODEV-4269): a host, the directory there, and what
/// happens to the session when the connection goes. An empty host means here.
struct RemoteFields: View {
    @Binding var host: String
    @Binding var directory: String
    @State private var recent = RecentHosts.load()
    @FocusState private var hostFocused: Bool
    @FocusState private var dirFocused: Bool

    private var isRemote: Bool { !host.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            HStack(spacing: Theme.Space.sm) {
                Image(systemName: "network")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .frame(width: 16)
                TextField("SSH host (optional): a ~/.ssh/config alias or user@host", text: $host)
                    .font(Theme.TextStyle.body)
                    .autocorrectionDisabled()
                    .focused($hostFocused)
                    .modifier(SheetTextField(focused: hostFocused))
                    .accessibilityIdentifier("newsession.ssh.host")
                if !recent.isEmpty {
                    Menu("Recent") {
                        ForEach(recent, id: \.self) { h in Button(h) { host = h } }
                    }
                    .fixedSize()
                }
            }
            if isRemote {
                if let problem = RemoteTarget.problem(host) {
                    Text(problem)
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.danger))
                        .accessibilityIdentifier("newsession.ssh.problem")
                }
                TextField("Directory on that machine (optional, ~ is its home)", text: $directory)
                    .font(Theme.mono(.callout))
                    .focused($dirFocused)
                    .modifier(SheetTextField(focused: dirFocused))
                    .accessibilityIdentifier("newsession.ssh.directory")
                Text(RemoteTarget.survivalNote)
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("newsession.ssh.survival")
            }
        }
    }
}

/// New Shell in Directory… (SMOODEV-4111): the same directory field as the
/// agent dialog — search your repos, paste a path, or Browse… — and nothing
/// else. Start opens a shell there in a new tab; the pick is remembered as
/// the next ⌘N's fallback directory.
struct NewShellSheet: View {
    @ObservedObject var app: AppController
    var start: (String) -> Void
    var startRemote: (RemoteTarget) -> Void = { _ in }
    var dismiss: () -> Void = {}
    @State private var directory = ""
    @State private var sshHost = ""
    @State private var remoteDirectory = ""

    private var isRemote: Bool { !sshHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    private var current: String {
        LastDirectory.load().flatMap { ShellLaunch.isDirectory($0) ? $0 : nil } ?? FileManager.default.homeDirectoryForCurrentUser.path
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text("New shell in directory")
                .font(Theme.TextStyle.sectionTitle)
                .foregroundStyle(Color(Theme.ink))
            if !isRemote { DirectoryField(app: app, chosen: $directory, current: current) { _ in } }
            RemoteFields(host: $sshHost, directory: $remoteDirectory)
            HStack(spacing: Theme.Space.sm) {
                Spacer()
                Button("Cancel") { dismiss() }
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
                Button("Open Shell") {
                    if isRemote {
                        guard let target = RemoteTarget.from(host: sshHost, cwd: remoteDirectory) else { return }
                        dismiss()
                        startRemote(target)
                        return
                    }
                    let dir = directory.nilIfEmpty ?? current
                    LastDirectory.remember(dir)
                    dismiss()
                    start(dir)
                }
                .buttonStyle(PresencePrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
                .disabled(isRemote && RemoteTarget.problem(sshHost) != nil)
                .accessibilityIdentifier("newshell.start")
            }
            .padding(.top, Theme.Space.xxs)
        }
        .padding(Theme.Space.xl)
        .frame(width: 540)
        .background(Color(Theme.panelGround))
    }
}

/// ⌃⌘N / the sidebar's + menu — the agent dialog, `flow.new`. ⌘N is a plain
/// shell now (SMOODEV-4111); this is the opt-in path. Zero friction (th-c103c1): pick a kind, hit Start.
/// The pearl, Jira key, worktree and title are INFERRED from where the work
/// already is — shown, not demanded — and every one of them is overridable
/// behind the disclosure. Start is never blocked on a missing pearl.
struct NewSessionSheet: View {
    @ObservedObject var app: AppController
    @State private var kind = ""
    @State private var prompt = ""
    @State private var showOverrides = false
    /// The directory the user picked (th-145e6b); empty means "the inferred one".
    @State private var directory = ""
    @State private var pearlId = ""
    @State private var title = ""
    @State private var sshHost = ""
    @State private var remoteDirectory = ""
    @FocusState private var promptFocused: Bool
    @FocusState private var pearlFocused: Bool
    @FocusState private var titleFocused: Bool
    var dismiss: () -> Void = {}

    private var selected: HarnessInfo? { app.store.harnesses.first { $0.name == kind } }
    private var isRemote: Bool { !sshHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    /// A remote harness is installed there, which only starting it can tell.
    private var launchable: Bool {
        if isRemote { return RemoteTarget.problem(sshHost) == nil && selected?.stateSource != "native" }
        return kind == "shell" || selected?.installed == true
    }
    private var context: InferredContext? { app.inferred }

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text("New session")
                .font(Theme.TextStyle.sectionTitle)
                .foregroundStyle(Color(Theme.ink))
            HarnessPicker(store: app.store, kind: $kind)
            if isRemote {
                if selected?.stateSource == "native" {
                    Text("\(selected?.displayName ?? kind) reports to a local daemon, so it can't run over SSH yet")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                } else if kind != "shell" {
                    Text("It must be installed on that machine. SmoothFlow reads its state from the screen, so there are no approval prompts in the Inbox.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                }
            } else if let h = selected, !h.installed {
                Text(h.reason ?? "not installed")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                if let fix = h.health?.fix { HarnessFixLine(fix: fix) }
            } else if let h = selected, h.isDegraded, let health = h.health {
                // th-51bf88: still startable, but say what will be missing and how to fix it.
                Text(health.reason ?? "needs setup")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                if let fix = health.fix { HarnessFixLine(fix: fix) }
            } else if let h = selected, h.stateSource == "native" {
                Text("native state — \(h.displayName) reports its own turns to the engine")
                    .font(Theme.TextStyle.micro)
                    .foregroundStyle(Color(Theme.faint))
            }
            if !isRemote {
                DirectoryField(app: app, chosen: $directory, current: context?.worktree ?? "") { path in
                    Task { await app.loadInference(cwd: path) }
                }
                inferredContext
            }
            RemoteFields(host: $sshHost, directory: $remoteDirectory)
            TextField("Prompt (optional)", text: $prompt, axis: .vertical)
                .font(Theme.TextStyle.body)
                .lineLimit(3...6)
                .focused($promptFocused)
                .modifier(SheetTextField(focused: promptFocused))
            DisclosureGroup("Override context", isExpanded: $showOverrides) {
                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                    if !isRemote {
                        TextField("Pearl id (th-xxxxxx) — with no worktree, the engine creates one", text: $pearlId)
                            .font(Theme.mono(.callout))
                            .focused($pearlFocused)
                            .modifier(SheetTextField(focused: pearlFocused))
                    }
                    TextField("Title", text: $title)
                        .font(Theme.TextStyle.body)
                        .focused($titleFocused)
                        .modifier(SheetTextField(focused: titleFocused))
                }
                .padding(.top, Theme.Space.sm)
            }
            .font(Theme.TextStyle.label)
            .foregroundStyle(Color(Theme.muted))
            HStack(spacing: Theme.Space.sm) {
                Spacer()
                Button("Cancel") { dismiss() }
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
                Button("Start") { start() }
                    .buttonStyle(PresencePrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
                    .disabled(!launchable)
            }
            .padding(.top, Theme.Space.xxs)
        }
        .padding(Theme.Space.xl)
        .frame(width: 540)
        .background(Color(Theme.panelGround))
        .onAppear { if kind.isEmpty { kind = HarnessPicker.defaultKind(app.store) } }
        .task { await app.loadInference(cwd: app.inferSeedCwd) }
    }

    /// What the session will inherit if you just press Start.
    @ViewBuilder private var inferredContext: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        if let c = context {
            VStack(alignment: .leading, spacing: 2) {
                Text(c.title)
                    .font(Theme.TextStyle.body.weight(.medium))
                    .foregroundStyle(Color(Theme.ink))
                    .lineLimit(1)
                Text(c.summary)
                    .font(Theme.mono(.caption))
                    .foregroundStyle(Color(Theme.muted))
                    .lineLimit(2)
                if !c.isGit {
                    Text("not a git worktree — no pearl, no branch")
                        .font(Theme.TextStyle.micro)
                        .foregroundStyle(Color(Theme.faint))
                } else if c.pearlId == nil {
                    Text("no pearl here — starting anyway is fine")
                        .font(Theme.TextStyle.micro)
                        .foregroundStyle(Color(Theme.faint))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(Theme.Space.md)
            .background(Color(Theme.surface), in: cardShape)
            .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
        } else {
            Text("reading the context…")
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.faint))
        }
    }

    /// An override wins; otherwise the inferred value goes on the wire, so the
    /// session records exactly the context the dialog showed.
    private func start() {
        if isRemote {
            guard let target = RemoteTarget.from(host: sshHost, cwd: remoteDirectory) else { return }
            app.newSession(NewSession(kind: kind, prompt: prompt.nilIfEmpty, title: title.nilIfEmpty, remote: target))
            dismiss()
            return
        }
        let c = context
        app.newSession(NewSession(
            kind: kind,
            worktree: directory.nilIfEmpty ?? (pearlId.nilIfEmpty == nil ? c?.worktree.nilIfEmpty : nil),
            project: c?.project.nilIfEmpty,
            pearlId: pearlId.nilIfEmpty ?? c?.pearlId,
            prompt: prompt.nilIfEmpty,
            argv: nil,
            title: title.nilIfEmpty
        ))
        dismiss()
    }
}

/// Fan out: one prompt, N candidates → `flow.fanout.new`; compare → `flow.fanout.pick`.
struct FanOutSheet: View {
    @ObservedObject var store: FlowStore
    @ObservedObject var app: AppController
    var existingId: String?
    @State private var prompt = ""
    @State private var pearlId = ""
    @State private var candidates: [FanOutCandidate] = []
    @FocusState private var pearlFocused: Bool
    @FocusState private var promptFocused: Bool
    var dismiss: () -> Void = {}

    /// One candidate per visible, installed harness — the engine's list, in
    /// the user's order (th-0f6126); the Claude Code row gets the two flagship
    /// models when it is there.
    static func defaultCandidates(_ harnesses: [HarnessInfo]) -> [FanOutCandidate] {
        var out: [FanOutCandidate] = []
        for h in harnesses where h.installed {
            if h.name == "claude" {
                out.append(FanOutCandidate(kind: h.name, model: "opus-5", label: "\(h.name) · opus 5"))
                out.append(FanOutCandidate(kind: h.name, model: "fable-5.1", label: "\(h.name) · fable 5.1"))
            } else {
                out.append(FanOutCandidate(kind: h.name, model: nil, label: h.name))
            }
        }
        return out
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text("Fan out · one prompt, N worktrees, pick the winner")
                .font(Theme.TextStyle.sectionTitle)
                .foregroundStyle(Color(Theme.ink))
            if let f = existingId.flatMap({ store.fanOuts[$0] }) {
                compare(f)
            } else {
                compose
            }
        }
        .padding(Theme.Space.xl)
        .frame(width: 720)
        .background(Color(Theme.panelGround))
        .onAppear { if candidates.isEmpty { candidates = Self.defaultCandidates(store.harnesses) } }
    }

    private var compose: some View {
        let fieldShape = RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous)
        return VStack(alignment: .leading, spacing: Theme.Space.md) {
            TextField("Pearl id", text: $pearlId)
                .font(Theme.mono(.callout))
                .focused($pearlFocused)
                .modifier(SheetTextField(focused: pearlFocused))
            TextField("Prompt", text: $prompt, axis: .vertical)
                .font(Theme.TextStyle.body)
                .lineLimit(3...8)
                .focused($promptFocused)
                .modifier(SheetTextField(focused: promptFocused))
            Text("CANDIDATES")
                .font(Theme.TextStyle.sectionHeader)
                .tracking(0.7)
                .foregroundStyle(Color(Theme.faint))
                .padding(.top, Theme.Space.xxs)
            ForEach(candidates.indices, id: \.self) { i in
                HStack(spacing: Theme.Space.sm) {
                    HarnessPicker(store: store, kind: $candidates[i].kind, includeShell: false)
                        .labelsHidden()
                        .frame(width: 150)
                    TextField("model", text: Binding(get: { candidates[i].model ?? "" }, set: { candidates[i].model = $0.nilIfEmpty }))
                        .textFieldStyle(.plain)
                        .foregroundStyle(Color(Theme.ink))
                        .padding(.horizontal, Theme.Space.sm)
                        .padding(.vertical, Theme.Space.xs)
                        .background(Color(Theme.fieldGround), in: fieldShape)
                        .overlay(fieldShape.strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
                        .frame(width: 140)
                    TextField("label", text: $candidates[i].label)
                        .textFieldStyle(.plain)
                        .foregroundStyle(Color(Theme.ink))
                        .padding(.horizontal, Theme.Space.sm)
                        .padding(.vertical, Theme.Space.xs)
                        .background(Color(Theme.fieldGround), in: fieldShape)
                        .overlay(fieldShape.strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
                    Button("−") { candidates.remove(at: i) }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .controlSize(.small)
                }
                .font(Theme.mono(.callout))
            }
            Button("+ add") {
                let k = HarnessPicker.defaultKind(store, includeShell: false)
                candidates.append(FanOutCandidate(kind: k, model: nil, label: k))
            }
            .buttonStyle(PresenceSecondaryButtonStyle())
            .controlSize(.small)
            Text("one child pearl each · stale-base guard is the engine's")
                .font(Theme.TextStyle.micro)
                .foregroundStyle(Color(Theme.faint))
            HStack(spacing: Theme.Space.sm) {
                Spacer()
                Button("Cancel") { dismiss() }
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
                Button("Fan out") { app.fanoutNew(prompt: prompt, pearlId: pearlId.nilIfEmpty, candidates: candidates); dismiss() }
                    .buttonStyle(PresencePrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
                    .disabled(prompt.isEmpty || candidates.isEmpty || candidates.contains { c in store.harnesses.first { $0.name == c.kind }?.installed != true })
            }
        }
    }

    private func compare(_ f: FanOut) -> some View {
        let cands = (store.fanOutCandidates[f.id] ?? []).compactMap { store.sessions[$0] }
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        return VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text(f.prompt)
                .font(Theme.TextStyle.body)
                .foregroundStyle(Color(Theme.ink))
            if let b = f.baseCommit {
                Text("base: \(b)")
                    .font(Theme.mono(.caption))
                    .foregroundStyle(Color(Theme.muted))
            }
            HStack(alignment: .top, spacing: Theme.Space.md) {
                ForEach(Array(cands.enumerated()), id: \.element.id) { i, s in
                    VStack(alignment: .leading, spacing: Theme.Space.sm) {
                        HStack(spacing: Theme.Space.xs) {
                            StateDot(session: s)
                            Text("\(Character(UnicodeScalar(65 + i)!)) · \(s.title)")
                                .font(Theme.TextStyle.cardTitle)
                                .foregroundStyle(Color(Theme.ink))
                        }
                        Text(Theme.stateLabel(s) + " · " + Theme.relative(s.updatedAt))
                            .font(Theme.TextStyle.caption)
                            .foregroundStyle(Color(Theme.muted))
                        Text(s.worktree)
                            .font(Theme.mono(.caption))
                            .foregroundStyle(Color(Theme.faint))
                            .lineLimit(1)
                        if let d = app.handoffs[s.id]?.handoff?.dirty {
                            Text("\(d.count) files")
                                .font(Theme.TextStyle.caption)
                                .foregroundStyle(Color(Theme.muted))
                        }
                        HStack(spacing: Theme.Space.sm) {
                            Button("Pick winner") { app.fanoutPick(fanOutId: f.id, winner: s.id); dismiss() }
                                .buttonStyle(PresencePrimaryButtonStyle())
                                .disabled(s.state != .done || f.winnerSessionId != nil)
                            Button("Open") { app.focus(s.id); dismiss() }
                                .buttonStyle(PresenceSecondaryButtonStyle())
                        }
                        .controlSize(.small)
                    }
                    .padding(Theme.Space.md)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color(Theme.surface), in: cardShape)
                    .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
                    .task { await app.loadHandoff(for: s.id) }
                }
            }
            Text("Pick winner → th worktree merge · the losers' worktrees and child pearls are GC'd, transcripts kept.")
                .font(Theme.TextStyle.micro)
                .foregroundStyle(Color(Theme.faint))
            HStack {
                Spacer()
                Button("Close") { dismiss() }
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
            }
        }
    }
}

extension String {
    var nilIfEmpty: String? { isEmpty ? nil : self }
}

extension NSViewController {
    /// Present a SwiftUI sheet from an AppKit controller; the view gets a
    /// `dismiss` closure (SwiftUI's Environment dismiss does not end
    /// NSViewController sheets reliably).
    @MainActor
    func presentSheet<V: View>(_ make: (@escaping () -> Void) -> V) {
        var host: NSHostingController<V>?
        let view = make { [weak self] in if let host { self?.dismiss(host) } }
        host = NSHostingController(rootView: view)
        presentAsSheet(host!)
    }
}
