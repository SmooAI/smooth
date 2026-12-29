import SwiftUI

/// Start something new: say what, and an agent is on it. Where, and who, are
/// filled in already.
struct StartSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let client: FlowClient
    /// The folder it was opened from.
    var root: String?
    /// Goes to what was started.
    var onStarted: (HomeRoute) -> Void = { _ in }

    private enum Spot: Hashable { case folder(String), new, clone, shell }

    @State private var spot: Spot?
    @State private var name = ""
    @State private var repository = ""
    /// Said by the person; until then it depends on the place.
    @State private var trust: Bool?
    @State private var team: Team?
    @State private var teams: Teams?
    @State private var isChoosing = false
    @State private var isBusy = false
    @State private var refusal: String?
    @FocusState private var isWriting: Bool

    private static let home = "~"
    private static let draft = "start"

    private var store: FlowStore { client.store }
    private var board: Board? { client.board.board }
    /// The most recent folder first: it is the likely one.
    private var folders: [Folder] { board?.folders(withUnused: true) ?? [] }
    /// A Mac from before this can only start a session in a folder it has.
    private var isOld: Bool { board?.usual == nil }

    private var chosen: Spot { spot ?? .folder(folder) }
    @State private var lastFolder: String?
    private var folder: String { lastFolder ?? root ?? folders.first?.root ?? Self.home }

    /// Kept outside the sheet, so a slip of the thumb doesn't lose it.
    private var said: Binding<String> {
        Binding { client.board.drafts[Self.draft] ?? "" } set: { client.board.drafts[Self.draft] = $0 }
    }

    private var files: PhoneFiles { client.board.files(for: Self.draft) }

    private var suggested: String { Start.suggestedFolder(for: said.wrappedValue) }

    private var start: Start {
        let place: Start.Place = switch chosen {
        case let .folder(root): .folder(root)
        case .shell: .folder(folder)
        case .new: .new(name.isEmpty ? suggested : name)
        case .clone: .clone(repository)
        }
        // Nothing is in a folder that is only being made; a clone is somebody's code.
        return Start(said: said.wrappedValue, place: place, team: team, trust: trust ?? (chosen == .new))
    }

    private func title(of root: String) -> String {
        root == Self.home ? "Home folder" : folders.first { $0.root == root }?.name ?? (root as NSString).lastPathComponent
    }

    private var action: String {
        if isBusy { return chosen == .clone ? "Cloning…" : "Starting…" }
        if chosen == .shell { return "Open a terminal in \(title(of: folder))" }
        guard start.folderName != nil else { return "Start" }
        if case let .folder(root) = chosen { return "Start in \(title(of: root))" }
        return "Start in \(start.folderName ?? "")"
    }

    var body: some View {
        NavigationStack {
            ScrollViewReader { proxy in ScrollView {
                VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
                    if chosen != .shell { prompt }
                    place
                    if chosen != .shell { people.id("people") }
                }
                .padding(FlowTheme.Space.lg)
            }
            // The choices open below the edge, and the templates come a little later.
            .task(id: [isChoosing, teams != nil]) {
                guard isChoosing else { return }
                isWriting = false
                try? await Task.sleep(for: .milliseconds(60))
                withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { proxy.scrollTo("people", anchor: .top) }
            }
            }
            .scrollDismissesKeyboard(.immediately)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    FlowHairline()
                    if let refusal {
                        FlowInlineError(message: refusal, identifier: "start.refusal") { self.refusal = nil }
                            .padding(.horizontal, FlowTheme.Space.lg)
                            .padding(.top, FlowTheme.Space.sm)
                    }
                    Button(action, action: go)
                        .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                        .disabled(isBusy || (chosen != .shell && !(start.isReady && files.canGo(with: said.wrappedValue))))
                        .accessibilityIdentifier("start.go")
                        .padding(.horizontal, FlowTheme.Space.lg)
                        .padding(.vertical, FlowTheme.Space.sm + 2)
                }
                .background(FlowTheme.panelGround)
            }
            .background(FlowTheme.ground.ignoresSafeArea())
            .navigationTitle("Start")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }.foregroundStyle(FlowTheme.muted)
                }
            }
        }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .interactiveDismissDisabled(isBusy)
        .onAppear { isWriting = true }
    }

    private func header(_ text: String) -> some View {
        Text(text)
            .font(FlowTheme.TextStyle.sectionHeader)
            .foregroundStyle(FlowTheme.muted)
            .textCase(.uppercase)
            .accessibilityAddTraits(.isHeader)
    }

    // MARK: - What

    private var prompt: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
            header("What do you want to work on?")
            VStack(alignment: .leading, spacing: 0) {
                TextField("Describe it in your own words", text: said, axis: .vertical)
                    .lineLimit(2 ... 10)
                    .focused($isWriting)
                    .font(FlowTheme.TextStyle.body)
                    .foregroundStyle(FlowTheme.ink)
                    .accessibilityIdentifier("start.said")
                HStack(spacing: 0) {
                    AttachButton(files: files, id: "start.attach", isPlain: true)
                    AttachedRow(files: files, inset: 0)
                    Spacer(minLength: 0)
                }
                .padding([.leading, .bottom], -FlowTheme.Space.sm)
            }
            .modifier(FieldLook(isFocused: isWriting))
            .contentShape(Rectangle())
            .onTapGesture { isWriting = true }
            Text("Starts right away. Splits into tasks only if the job needs it.")
                .font(FlowTheme.TextStyle.caption)
                .foregroundStyle(FlowTheme.muted)
        }
    }

    // MARK: - Where

    private var place: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            header(store.daemon?.machineLabel.map { "Where on \($0)" } ?? "Where")
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: FlowTheme.Space.sm) {
                    ForEach(places, id: \.self) { root in
                        chip(title(of: root), id: "start.folder.\(root == Self.home ? "home" : title(of: root))", isOn: isIn(root)) {
                            lastFolder = root
                            if chosen != .shell { choose(.folder(root)) }
                        }
                    }
                }
                .padding(.horizontal, FlowTheme.Space.lg)
            }
            .padding(.horizontal, -FlowTheme.Space.lg)
            HStack(spacing: FlowTheme.Space.sm) {
                if !isOld {
                    chip("New folder", symbol: "plus", id: "start.new", isOn: chosen == .new) { choose(.new) }
                    chip("Clone repo", symbol: "arrow.down", id: "start.clone", isOn: chosen == .clone) { choose(.clone) }
                }
                chip("Terminal", symbol: "terminal", id: "start.shell", isOn: chosen == .shell) {
                    choose(chosen == .shell ? .folder(folder) : .shell)
                }
            }
            switch chosen {
            case .new:
                TextField(suggested.isEmpty ? "Folder name" : suggested, text: $name)
                    .modifier(PathLook())
                    .accessibilityIdentifier("start.new.name")
                if let parent = board?.newIn, let made = start.folderName {
                    Text("Makes \(FlowClientRules.abbreviate(parent, home: store.home))/\(made) with an empty Git repository.")
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                }
            case .clone:
                TextField("owner/repo or its address", text: $repository)
                    .keyboardType(.URL)
                    .modifier(PathLook())
                    .accessibilityIdentifier("start.clone.from")
            case .folder, .shell: EmptyView()
            }
            if !isOld, chosen != .shell {
                Toggle(isOn: Binding { start.trust } set: { trust = $0 }) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Trust this folder")
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.ink)
                        Text(chosen == .new ? "It is new, so the agent has no reason to stop and ask." : "The agent starts without asking. Files in it can then run code on your Mac.")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                    }
                }
                .tint(FlowTheme.online)
                .accessibilityIdentifier("start.trust")
            }
        }
    }

    /// The one it was opened from is there even when it isn't on the board.
    private var places: [String] {
        let known = folders.map(\.root)
        return (root.map { known.contains($0) ? [] : [$0] } ?? []) + known + [Self.home]
    }

    private func isIn(_ root: String) -> Bool {
        chosen == .folder(root) || (chosen == .shell && folder == root)
    }

    private func choose(_ next: Spot) {
        guard next != chosen else { return }
        // Trust was given for the place that was picked then.
        trust = nil
        refusal = nil
        withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { spot = next }
    }

    private func chip(_ name: String, symbol: String? = nil, id: String, isOn: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: FlowTheme.Space.xs) {
                if let symbol { Image(systemName: symbol).imageScale(.small).accessibilityHidden(true) }
                Text(name).lineLimit(1)
            }
            .font(FlowTheme.TextStyle.label)
            .foregroundStyle(isOn ? FlowTheme.ground : symbol == nil ? FlowTheme.ink : FlowTheme.muted)
            .padding(.horizontal, FlowTheme.Space.md)
            .padding(.vertical, FlowTheme.Space.sm)
            .background(isOn ? FlowTheme.ink : FlowTheme.surfaceElevated, in: Capsule())
            .overlay(Capsule().strokeBorder(isOn ? FlowTheme.ink : FlowTheme.border, lineWidth: 1))
            .frame(minHeight: FlowTheme.touchTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .accessibilityIdentifier(id)
    }

    // MARK: - Who

    private var harnesses: [String] {
        board.map(\.harnesses).flatMap { $0.isEmpty ? nil : $0 } ?? store.harnesses.filter(\.installed).map(\.name)
    }

    /// One agent without a model of its own is a harness, picked below.
    private var ready: [Teams.Template] { teams?.templates.filter { $0.missing.isEmpty && !$0.team.helpers.isEmpty } ?? [] }

    private var people: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            header("Who works on it")
            FlowSurfaceCard {
                VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                    HStack(spacing: FlowTheme.Space.md) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(team?.summary ?? "Auto · \(harnessTitle(board?.usual ?? store.defaultKind))")
                                .font(FlowTheme.TextStyle.cardTitle)
                                .foregroundStyle(FlowTheme.ink)
                                .accessibilityIdentifier("start.who")
                            Text(team?.helpers.isEmpty == false ? "The first one leads and gives the others work." : "One agent. It asks you before it gets help.")
                                .font(FlowTheme.TextStyle.caption)
                                .foregroundStyle(FlowTheme.muted)
                        }
                        Spacer(minLength: 0)
                        Button(isChoosing ? "Close" : "Change") {
                            withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { isChoosing.toggle() }
                        }
                        .buttonStyle(FlowSecondaryButtonStyle())
                        .accessibilityIdentifier("start.change")
                    }
                    if isChoosing { choices }
                }
            }
        }
    }

    private var choices: some View {
        VStack(alignment: .leading, spacing: 0) {
            choice("Auto", harnessTitle(board?.usual ?? store.defaultKind), id: "auto", nil)
            ForEach(harnesses, id: \.self) { h in
                choice(harnessTitle(h), "One agent, set up as on your Mac", id: h, Team(lead: Seat(role: "lead", on: h), helpers: []))
            }
            ForEach(ready) { t in
                choice(t.title, "\(t.about) \(t.team.summary).", id: t.name, t.team)
            }
        }
        .task {
            guard teams == nil, !isOld, case let .success(t) = await client.board.teams(root: board?.repos.first?.root) else { return }
            teams = t
        }
    }

    private func choice(_ name: String, _ about: String, id: String, _ value: Team?) -> some View {
        let isOn = team == value
        return Button {
            team = value
            withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { isChoosing = false }
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                Image(systemName: isOn ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(isOn ? FlowTheme.ink : FlowTheme.faint)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(name).font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.ink)
                    Text(about).font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.muted)
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(.vertical, FlowTheme.Space.xs)
            .frame(minHeight: FlowTheme.touchTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .accessibilityIdentifier("start.who.\(id)")
    }

    // MARK: - Go

    private func go() {
        refusal = nil
        if chosen == .shell {
            client.newShell(in: folder == Self.home ? nil : folder)
            return dismiss()
        }
        var start = start
        guard start.isReady, files.canGo(with: start.said), !isBusy else { return }
        start.said = files.message(start.said)
        if isOld {
            client.newSession(prompt: start.said, kind: team?.lead.on, in: folder == Self.home ? nil : folder)
            client.board.drafts[Self.draft] = nil
            files.clear()
            return dismiss()
        }
        isBusy = true
        isWriting = false
        Task { [start] in
            let result = await client.board.begin(start)
            isBusy = false
            switch result {
            case let .success(a):
                client.board.drafts[Self.draft] = nil
                files.clear()
                dismiss()
                if let id = a.id, let root = a.root { onStarted(.project(root: root, id: id)) } else if let agent = a.agent { onStarted(.agent(name: agent)) }
            case let .failure(said):
                refusal = said.text
            }
        }
    }
}

private struct FieldLook: ViewModifier {
    var isFocused = false

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
        content
            .padding(FlowTheme.Space.md)
            .background(FlowTheme.fieldGround, in: shape)
            .overlay(shape.strokeBorder(isFocused ? FlowTheme.borderFocused : FlowTheme.borderStrong, lineWidth: 1))
    }
}

private struct PathLook: ViewModifier {
    func body(content: Content) -> some View {
        content
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .font(FlowTheme.monoBody)
            .foregroundStyle(FlowTheme.ink)
            .modifier(FieldLook())
    }
}
