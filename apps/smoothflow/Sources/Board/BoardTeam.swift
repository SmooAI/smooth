import SwiftUI

// Who works on a project: pick a template, or say for each agent which harness,
// model and effort it runs on. Choosing helpers here is the approval to use them.

struct SeatFields: View {
    @Binding var seat: Seat
    let teams: Teams
    /// Nil for the leader, who can't be left out.
    var remove: (() -> Void)?

    var body: some View {
        let models = (teams.models[seat.on] ?? []).map(\.id)
        let efforts = teams.efforts(for: seat)
        GroupBox(remove == nil ? "Leader" : "Helper") {
            VStack(alignment: .leading, spacing: 8) {
                if remove != nil {
                    TextField("Name", text: Binding { seat.role } set: { seat.role = Self.role($0) })
                    TextField("What it is for (the leader reads this)", text: $seat.job)
                }
                Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 8) {
                    choice("Runs on", changing(\.on)) {
                        if teams.models[seat.on] == nil { Text("\(harnessTitle(seat.on)) (not installed)").tag(seat.on) }
                        ForEach(teams.harnesses, id: \.self) { Text(harnessTitle($0)).tag($0) }
                    }
                    choice("Model", changing(\.model)) {
                        Text("Its default").tag(String?.none)
                        if let m = seat.model, !models.contains(m) { Text(Seat.title(ofModel: m)).tag(String?.some(m)) }
                        ForEach(models, id: \.self) { Text(Seat.title(ofModel: $0)).tag(String?.some($0)) }
                    }
                    if !efforts.isEmpty || seat.effort != nil {
                        choice("Effort", changing(\.effort)) {
                            Text("Its default").tag(String?.none)
                            ForEach(efforts, id: \.self) { Text($0).tag(String?.some($0)) }
                        }
                    }
                }
                if let remove { Button("Remove", action: remove).controlSize(.small) }
            }
            .padding(6).frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func choice<V: Hashable>(_ name: String, _ value: Binding<V>, @ViewBuilder _ options: () -> some View) -> some View {
        GridRow {
            Text(name).foregroundStyle(.secondary).fixedSize()
            Picker(name, selection: value, content: options).labelsHidden().frame(maxWidth: 260, alignment: .leading)
        }
    }

    /// The name is part of the agent's own.
    static func role(_ typed: String) -> String {
        String(typed.lowercased().map { ("a" ... "z").contains($0) || ("0" ... "9").contains($0) ? $0 : "-" }.prefix(24))
    }

    private func changing<V>(_ path: WritableKeyPath<Seat, V>) -> Binding<V> {
        Binding { seat[keyPath: path] } set: { v in
            var next = seat
            next[keyPath: path] = v
            seat = teams.fitted(next, was: seat)
        }
    }
}

struct TeamFields: View {
    @Binding var team: Team
    let teams: Teams

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SeatFields(seat: $team.lead, teams: teams)
            // The name is being typed, so it can't be the identity.
            ForEach(team.helpers.indices, id: \.self) { i in
                // A row can outlive its helper by one draw.
                let helper = Binding { team.helpers.indices.contains(i) ? team.helpers[i] : Seat(role: "", on: "") } set: { if team.helpers.indices.contains(i) { team.helpers[i] = $0 } }
                SeatFields(seat: helper, teams: teams) { team.helpers.remove(at: i) }
            }
            if team.helpers.count < Team.maxHelpers {
                Button("Add a helper", systemImage: "plus") { team.addHelper(on: team.lead.on) }
            }
        }
    }
}

/// Where the agents start, and whether they may trust it. Off until the person
/// says so.
struct FolderFields: View {
    @Binding var dir: String
    @Binding var trust: Bool
    var known: [String] = []
    var hint = ""
    var isFixed = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                // Trust was given for the folder that stood there.
                TextField("Folder", text: Binding { dir } set: { if $0 != dir { dir = $0; trust = false } }, prompt: Text(hint))
                    .accessibilityIdentifier("folder.path")
                if !known.isEmpty {
                    Menu("Projects") { ForEach(known, id: \.self) { k in Button((k as NSString).abbreviatingWithTildeInPath) { pick(k) } } }.fixedSize()
                }
                Button("Choose…", action: choose)
            }
            .disabled(isFixed)
            Toggle(isOn: $trust) {
                Text("Let these agents trust this folder")
                Text("They start without asking you first. Files in it, such as hooks and settings, can then run code on this computer. Only for code you trust.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            .toggleStyle(.checkbox)
        }
    }

    private func pick(_ path: String) { if path != dir { dir = path; trust = false } }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        if !dir.isEmpty { panel.directoryURL = URL(fileURLWithPath: (dir as NSString).expandingTildeInPath) }
        if panel.runModal() == .OK, let url = panel.url { pick(url.path) }
    }
}

struct TemplateGrid: View {
    let teams: Teams
    let picked: Team
    let pick: (Team) -> Void

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 230), spacing: 12, alignment: .top)], alignment: .leading, spacing: 12) {
            ForEach(teams.templates) { t in
                let isOn = t.team.hasSameSeats(as: picked)
                Button { pick(t.team) } label: {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(t.title).font(.headline)
                            Spacer()
                            if isOn { Image(systemName: "checkmark.circle.fill").foregroundStyle(Color(Theme.coral)) }
                        }
                        if !t.about.isEmpty { Text(t.about) }
                        VStack(alignment: .leading, spacing: 2) {
                            Text("\(t.team.lead.runsOn) leads")
                            ForEach(t.team.helpers, id: \.role) { Text("\($0.role): \($0.runsOn)") }
                        }
                        .font(.caption).foregroundStyle(.secondary)
                        if !t.why.isEmpty { Text(t.why).font(.caption).foregroundStyle(.secondary) }
                        ForEach(t.missing, id: \.self) { Text("Can't be used here: \($0)").font(.caption).foregroundStyle(.secondary) }
                    }
                    .multilineTextAlignment(.leading)
                    .modifier(CardLook(isOn: isOn))
                }
                .buttonStyle(.plain).disabled(!t.missing.isEmpty).opacity(t.missing.isEmpty ? 1 : 0.5)
                .accessibilityAddTraits(isOn ? .isSelected : [])
            }
        }
    }
}

struct CardLook: ViewModifier {
    var isOn = false
    @State private var isOver = false

    func body(content: Content) -> some View {
        content.padding(14).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Color.primary.opacity(isOver ? 0.08 : 0.04), in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(isOn ? Color(Theme.coral) : Color.primary.opacity(0.1), lineWidth: isOn ? 2 : 1))
            .contentShape(Rectangle())
            .onHover { isOver = $0 }
    }
}

/// The team of a project that exists already.
struct TeamPage: View {
    let project: Project
    let story: Story?
    let lead: String?
    let actions: BoardActions
    @State private var teams: Teams?
    @State private var problem = ""
    @State private var draft: Team?
    @State private var name = ""
    @State private var isBusy = false

    var body: some View {
        if let story, let teams {
            let team = story.team ?? .alone
            if let now = draft { editor(now, team, teams) } else { summary(team, story.seats) }
        } else {
            Text(problem.isEmpty ? "Asking which models there are…" : problem).foregroundStyle(.secondary).task { await readTeams() }
        }
    }

    private func readTeams() async {
        switch await actions.store.teams(root: project.root) {
        case let .success(t): teams = t
        case let .failure(said): problem = said.text
        }
    }

    @ViewBuilder
    private func summary(_ team: Team, _ seats: [String: String]) -> some View {
        seat("Leader", team.lead, agent: lead)
        ForEach(team.helpers, id: \.role) { seat($0.role, $0, agent: seats[$0.role]) }
        if team.helpers.isEmpty { Text("No helpers. The leader works on its own.").foregroundStyle(.secondary) }
        Text("They start in \(((team.dir ?? project.root) as NSString).abbreviatingWithTildeInPath)\(team.trust == true ? " and may trust it" : "").")
            .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        Button("Change the team") { draft = team }
    }

    private func seat(_ title: String, _ s: Seat, agent: String?) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).fontWeight(.medium)
            Text(s.runsOn)
            if !s.job.isEmpty { Text(s.job).font(.caption).foregroundStyle(.secondary) }
            if let agent { Button("Agent: \(agent)") { actions.open(.agent(agent)) }.buttonStyle(.plain).foregroundStyle(Color(Theme.teal)).font(.caption) }
        }
    }

    @ViewBuilder
    private func editor(_ now: Team, _ team: Team, _ teams: Teams) -> some View {
        TeamFields(team: Binding { draft ?? now } set: { draft = $0 }, teams: teams)
        FolderFields(dir: Binding { draft?.dir ?? "" } set: { draft?.dir = $0.isEmpty ? nil : $0 },
                     trust: Binding { draft?.trust ?? false } set: { draft?.trust = $0 }, hint: project.root)
        Text(lead.map { "\($0) hears about new helpers when it next looks at the project. A new leader starts only when this one has stopped." }
            ?? "This is who starts next.")
            .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        HStack {
            PrimaryButton(title: "Save", isEnabled: !isBusy && !now.isSame(as: team)) {
                run {
                    let key = Stories.Key(root: project.root, id: project.card.id)
                    if await actions.act("team", BoardStore.TeamBody(root: project.root, id: project.card.id, team: now), then: [key]) != nil { draft = nil }
                }
            }
            Button("Cancel") { draft = nil }
        }
        HStack {
            TextField("Template name", text: $name)
            Button("Keep as a template") {
                run {
                    if await actions.act("template", BoardStore.TemplateBody(root: project.root, name: name.trimmed, team: now)) != nil { name = "" }
                }
            }
            .disabled(isBusy || name.trimmed.isEmpty)
        }
    }

    private func run(_ what: @escaping () async -> Void) {
        isBusy = true
        Task { await what(); isBusy = false }
    }
}
