import SwiftUI

/// What is typed on the Start page. Kept outside the view, so it is still there
/// after a look at something else.
@MainActor
@Observable
final class StartForm {
    enum Spot: String, CaseIterable {
        case folder = "Folder"
        case new = "New folder"
        case clone = "Clone repo"
    }

    var said = ""
    /// Trust was given for the place that was picked then.
    var spot = Spot.folder { didSet { if spot != oldValue { trusts = nil } } }
    var dir = ""
    var name = ""
    var repository = ""
    /// Said by the person; until then it depends on the place.
    private var trusts: Bool?
    /// Nil for the usual agent.
    var team: Team?
    private(set) var teams: Teams?
    private(set) var problem: String?
    private(set) var isBusy = false

    var suggested: String { Start.suggestedFolder(for: said) }
    /// Nothing is in a folder that is only being made; a clone is somebody's code.
    var trust: Bool {
        get { trusts ?? (spot == .new) }
        set { trusts = newValue }
    }

    var start: Start {
        let place: Start.Place = switch spot {
        case .folder: .folder(dir.trimmed)
        case .new: .new(name.trimmed.isEmpty ? suggested : name)
        case .clone: .clone(repository)
        }
        return Start(said: said, place: place, team: team, trust: trust)
    }

    var canStart: Bool { !isBusy && start.isReady }

    /// What Start is about to do, or what is missing for it.
    func plan(newIn: String?) -> String {
        guard !said.trimmed.isEmpty else { return "Say what to work on first." }
        guard let folder = start.folderName else { return spot == .clone ? "Say which repository." : spot == .new ? "Name the folder." : "Choose a folder." }
        let place = "\(((newIn ?? "~/dev") as NSString).abbreviatingWithTildeInPath)/\(folder)"
        return switch spot {
        case .folder: "⌘↩ starts it in \(folder)."
        case .new: "⌘↩ makes \(place) and starts it there."
        case .clone: "⌘↩ clones it into \(place) and starts it there."
        }
    }

    /// Opened from a folder's page.
    func use(folder: String) {
        guard folder != dir || spot != .folder else { return }
        (spot, dir, trusts) = (.folder, folder, nil)
    }

    func prepare(_ store: BoardStore) async {
        if dir.isEmpty { dir = store.board?.folders(withUnused: true).first?.root ?? "" }
        // Only needed once somebody wants to choose, so a failure is said there.
        if case let .success(t) = await store.teams(root: store.board?.repos.first?.root) { teams = t }
    }

    func go(_ actions: BoardActions) async {
        guard canStart else { return }
        isBusy = true
        problem = nil
        defer { isBusy = false }
        switch await actions.store.begin(start) {
        case let .failure(said): problem = said.text
        case let .success(a):
            (said, name, repository, spot, trusts, team) = ("", "", "", .folder, nil, nil)
            if let root = a.root, let id = a.id { actions.open(.project(root: root, id: id)) } else if let agent = a.agent { actions.open(.agent(agent)) }
        }
    }
}

/// Start, always in sight however long the page is.
struct StartBar: View {
    @Bindable var form: StartForm
    let actions: BoardActions

    var body: some View {
        HStack(spacing: Theme.Space.md) {
            PrimaryButton(title: !form.isBusy ? "Start" : form.spot == .clone ? "Cloning…" : "Starting…", isEnabled: form.canStart) { Task { await form.go(actions) } }
                .controlSize(.large)
                .keyboardShortcut(.return, modifiers: .command)
                .accessibilityIdentifier("start.go")
            Text(form.problem ?? form.plan(newIn: actions.store.board?.newIn))
                .font(Theme.TextStyle.callout)
                .foregroundStyle(Color(form.problem == nil ? Theme.muted : Theme.danger))
                .textSelection(.enabled)
                .lineLimit(3)
                .accessibilityIdentifier("start.plan")
        }
        .padding(.horizontal, Theme.Space.xxl)
        .padding(.vertical, Theme.Space.md)
        .frame(maxWidth: Theme.Chrome.pageMaxWidth, alignment: .leading)
        .frame(maxWidth: .infinity)
        .background(Color(Theme.panelGround))
        .overlay(alignment: .top) { PresenceDivider() }
    }
}

/// Start something new: say what, and an agent is on it. Where, and who, are
/// filled in already.
struct StartPage: View {
    @Bindable var form: StartForm
    let board: Board
    let actions: BoardActions
    @FocusState private var isWriting: Bool
    @State private var isChoosing = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xl) {
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Text("Start something new")
                    .font(Theme.TextStyle.pageTitle)
                    .foregroundStyle(Color(Theme.ink))
                    .accessibilityIdentifier("start.title")
                Text("Describe the idea. An agent gets to work right away, and splits it into tasks only if the job needs it.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
            }
            card {
                VStack(alignment: .leading, spacing: Theme.Space.lg) {
                    prompt
                    place
                }
            }
            card { people }
        }
        .frame(maxWidth: Theme.Chrome.formMaxWidth, alignment: .leading)
        .onAppear { isWriting = true }
        .task { await form.prepare(actions.store) }
    }

    private func card(@ViewBuilder _ content: () -> some View) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.xl, style: .continuous)
        return content()
            .padding(Theme.Space.lg)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(Theme.surface), in: shape)
            .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }

    private func label(_ text: String) -> some View {
        Text(text)
            .font(Theme.TextStyle.label.weight(.semibold))
            .foregroundStyle(Color(Theme.ink))
    }

    private var prompt: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        return VStack(alignment: .leading, spacing: Theme.Space.xs) {
            label("What do you want to work on?")
            ZStack(alignment: .topLeading) {
                if form.said.isEmpty {
                    Text("Describe it in your own words…")
                        .font(Theme.TextStyle.body)
                        .foregroundStyle(Color(Theme.faint))
                        .padding(.horizontal, Theme.Space.md + 3)
                        .padding(.vertical, Theme.Space.sm + 2)
                        .allowsHitTesting(false)
                }
                TextEditor(text: $form.said)
                    .font(Theme.TextStyle.body)
                    .foregroundStyle(Color(Theme.ink))
                    .focused($isWriting)
                    .scrollContentBackground(.hidden)
                    .padding(.horizontal, Theme.Space.sm)
                    .padding(.vertical, Theme.Space.xs)
                    .accessibilityIdentifier("start.said")
            }
            .frame(height: 116)
            .background(Color(Theme.fieldGround), in: shape)
            .overlay(shape.strokeBorder(Color(isWriting ? Theme.borderFocused : Theme.borderStrong), lineWidth: 1))
        }
    }

    // MARK: where

    private var place: some View {
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            HStack(spacing: Theme.Space.sm) {
                label("Where")
                Spacer(minLength: 0)
                // The likely ones, one click away.
                ForEach(board.folders(withUnused: true).prefix(3)) { f in recent(f) }
            }
            Picker("Where", selection: $form.spot) {
                ForEach(StartForm.Spot.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .fixedSize()
            .accessibilityIdentifier("start.where")
            switch form.spot {
            case .folder:
                FolderFields(dir: $form.dir, trust: $form.trust, known: board.folders(withUnused: true).map(\.root))
            case .new:
                HStack(spacing: Theme.Space.xxs) {
                    Text("\(((board.newIn ?? "~/dev") as NSString).abbreviatingWithTildeInPath)/")
                        .font(Theme.mono(.callout))
                        .foregroundStyle(Color(Theme.muted))
                    path($form.name, hint: form.suggested.isEmpty ? "folder-name" : form.suggested, id: "start.new.name")
                }
                TrustToggle(title: "Trust this new folder", about: "It is empty, so the agents have no reason to stop and ask.", isOn: $form.trust)
            case .clone:
                path($form.repository, hint: "owner/repo or its address", id: "start.clone.from")
                TrustToggle(title: "Trust this repository", about: TrustToggle.warning, isOn: $form.trust)
            }
        }
    }

    private func recent(_ f: Folder) -> some View {
        let isOn = form.spot == .folder && form.dir == f.root
        return Button { form.use(folder: f.root) } label: {
            Text(f.name)
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(isOn ? Theme.ink : Theme.muted))
                .lineLimit(1)
                .padding(.horizontal, Theme.Space.sm)
                .padding(.vertical, 3)
                .background(Color(Theme.surfaceElevated), in: Capsule())
                .overlay(Capsule().strokeBorder(Color(isOn ? Theme.borderFocused : Theme.border), lineWidth: 1))
        }
        .buttonStyle(.plain)
        .help(f.root)
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .accessibilityIdentifier("start.folder.\(f.name)")
    }

    private func path(_ text: Binding<String>, hint: String, id: String) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        return TextField("", text: text)
            .textFieldStyle(.plain)
            // A prompt of the field itself is drawn as dark as what is typed.
            .background(alignment: .leading) {
                if text.wrappedValue.isEmpty { Text(hint).foregroundStyle(Color(Theme.faint)).lineLimit(1).allowsHitTesting(false) }
            }
            .font(Theme.mono(.callout))
            .foregroundStyle(Color(Theme.ink))
            .padding(.horizontal, Theme.Space.md)
            .padding(.vertical, Theme.Space.sm)
            .background(Color(Theme.fieldGround), in: shape)
            .overlay(shape.strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
            .accessibilityIdentifier(id)
    }

    // MARK: who

    private var people: some View {
        VStack(alignment: .leading, spacing: Theme.Space.lg) {
            HStack(spacing: Theme.Space.md) {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    HStack(spacing: Theme.Space.sm) {
                        label("Who works on it")
                        Text(form.team?.summary ?? "Auto · \(harnessTitle(board.usual ?? "claude"))")
                            .font(Theme.TextStyle.caption)
                            .foregroundStyle(Color(Theme.ink))
                            .padding(.horizontal, Theme.Space.sm)
                            .padding(.vertical, 3)
                            .background(Color(Theme.surfaceElevated), in: Capsule())
                            .accessibilityIdentifier("start.who")
                    }
                    Text(form.team?.helpers.isEmpty == false
                        ? "The leader gives helpers work when it needs them. Picking them here is your permission for that; a helper costs nothing until then."
                        : "One agent. It asks you before it gets help.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
                if form.team != nil { Button("Use Auto") { form.team = nil }.buttonStyle(PresenceSecondaryButtonStyle()) }
                Button(isChoosing ? "Close" : "Change…") { withAnimation(Theme.transition(reduceMotion: reduceMotion)) { isChoosing.toggle() } }
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .accessibilityIdentifier("start.change")
            }
            if isChoosing {
                if let teams = form.teams {
                    TemplateGrid(teams: teams, picked: form.team) { form.team = $0 }
                    TeamFields(team: Binding { form.team ?? Team(lead: Seat(role: "lead", on: board.usual ?? "claude"), helpers: []) } set: { form.team = $0 }, teams: teams)
                        .frame(maxWidth: 500, alignment: .leading)
                } else {
                    Text("Asking which models there are…")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                }
            }
        }
    }
}
