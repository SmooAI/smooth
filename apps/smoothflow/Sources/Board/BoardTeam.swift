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
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        let fieldShape = RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            HStack {
                Text(remove == nil ? "LEADER" : "HELPER")
                    .font(Theme.TextStyle.sectionHeader)
                    .tracking(0.7)
                    .foregroundStyle(Color(Theme.faint))
                Spacer()
                if let remove {
                    Button("Remove", action: remove)
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .controlSize(.small)
                }
            }

            if remove != nil {
                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                    TextField("Name", text: Binding { seat.role } set: { seat.role = Self.role($0) })
                        .textFieldStyle(.plain)
                        .font(Theme.TextStyle.body)
                        .foregroundStyle(Color(Theme.ink))
                        .padding(.horizontal, Theme.Space.sm + 2)
                        .padding(.vertical, Theme.Space.xs + 1)
                        .background(Color(Theme.fieldGround), in: fieldShape)
                        .overlay(fieldShape.strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
                    TextField("What it is for (the leader reads this)", text: $seat.job)
                        .textFieldStyle(.plain)
                        .font(Theme.TextStyle.body)
                        .foregroundStyle(Color(Theme.ink))
                        .padding(.horizontal, Theme.Space.sm + 2)
                        .padding(.vertical, Theme.Space.xs + 1)
                        .background(Color(Theme.fieldGround), in: fieldShape)
                        .overlay(fieldShape.strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
                }
            }

            Grid(alignment: .leading, horizontalSpacing: Theme.Space.md, verticalSpacing: Theme.Space.sm) {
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
        }
        .padding(Theme.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(Theme.surface), in: cardShape)
        .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }

    private func choice<V: Hashable>(_ name: String, _ value: Binding<V>, @ViewBuilder _ options: () -> some View) -> some View {
        GridRow {
            Text(name)
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.muted))
                .fixedSize()
            Picker(name, selection: value, content: options)
                .labelsHidden()
                .frame(maxWidth: 240, alignment: .leading)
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
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            SeatFields(seat: $team.lead, teams: teams)
            // The name is being typed, so it can't be the identity.
            ForEach(team.helpers.indices, id: \.self) { i in
                // A row can outlive its helper by one draw.
                let helper = Binding { team.helpers.indices.contains(i) ? team.helpers[i] : Seat(role: "", on: "") } set: { if team.helpers.indices.contains(i) { team.helpers[i] = $0 } }
                SeatFields(seat: helper, teams: teams) { team.helpers.remove(at: i) }
            }
            if team.helpers.count < Team.maxHelpers {
                Button("Add a helper", systemImage: "plus") { team.addHelper(on: team.lead.on) }
                    .buttonStyle(PresenceSecondaryButtonStyle())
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
    @FocusState private var isPathFocused: Bool

    var body: some View {
        let fieldShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            HStack(spacing: Theme.Space.sm) {
                // Trust was given for the folder that stood there.
                TextField("Folder", text: Binding { dir } set: { if $0 != dir { dir = $0; trust = false } }, prompt: Text(hint).foregroundStyle(Color(Theme.faint)))
                    .textFieldStyle(.plain)
                    .font(Theme.mono(.callout))
                    .foregroundStyle(Color(Theme.ink))
                    .focused($isPathFocused)
                    .padding(.horizontal, Theme.Space.md)
                    .padding(.vertical, Theme.Space.sm)
                    .background(Color(Theme.fieldGround), in: fieldShape)
                    .overlay(fieldShape.strokeBorder(Color(isPathFocused ? Theme.borderFocused : Theme.borderStrong), lineWidth: 1))
                    .accessibilityIdentifier("folder.path")
                if !known.isEmpty {
                    Menu("Projects") {
                        ForEach(known, id: \.self) { k in Button((k as NSString).abbreviatingWithTildeInPath) { pick(k) } }
                    }
                    .fixedSize()
                }
                Button("Choose…", action: choose)
                    .buttonStyle(PresenceSecondaryButtonStyle())
            }
            .disabled(isFixed)

            TrustToggle(title: "Let these agents trust this folder", about: TrustToggle.warning, isOn: $trust)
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

struct TrustToggle: View {
    static let warning = "They start without asking you first. Files in it, such as hooks and settings, can then run code on this computer. Only for code you trust."

    let title: String
    let about: String
    @Binding var isOn: Bool

    var body: some View {
        Toggle(isOn: $isOn) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(Theme.TextStyle.label)
                    .foregroundStyle(Color(Theme.ink))
                Text(about)
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .toggleStyle(PresenceCheckboxToggleStyle())
        .padding(.top, Theme.Space.xxs)
    }
}

struct TemplateGrid: View {
    let teams: Teams
    let picked: Team?
    let pick: (Team) -> Void

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 230), spacing: Theme.Space.md, alignment: .top)], alignment: .leading, spacing: Theme.Space.md) {
            ForEach(teams.templates) { t in
                let isOn = picked.map(t.team.hasSameSeats) ?? false
                let rosterShape = RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous)
                Button { pick(t.team) } label: {
                    VStack(alignment: .leading, spacing: Theme.Space.sm) {
                        HStack(alignment: .center, spacing: Theme.Space.xs) {
                            Text(t.title)
                                .font(Theme.TextStyle.cardTitle)
                                .foregroundStyle(Color(Theme.ink))
                            Spacer()
                            if isOn {
                                Image(systemName: "checkmark.circle.fill")
                                    .font(Theme.TextStyle.body)
                                    .foregroundStyle(Color(Theme.coral))
                            } else {
                                Circle()
                                    .strokeBorder(Color(Theme.borderStrong), lineWidth: 1.25)
                                    .frame(width: 14, height: 14)
                            }
                        }
                        if !t.about.isEmpty {
                            Text(t.about)
                                .font(Theme.TextStyle.callout)
                                .foregroundStyle(Color(Theme.muted))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                            seatLine(role: "lead", value: t.team.lead.runsOn)
                            ForEach(t.team.helpers, id: \.role) { seatLine(role: $0.role, value: $0.runsOn) }
                        }
                        .padding(.horizontal, Theme.Space.sm)
                        .padding(.vertical, Theme.Space.xs + 1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color(Theme.fieldGround), in: rosterShape)
                        .overlay(rosterShape.strokeBorder(Color(Theme.border), lineWidth: 1))

                        if !t.why.isEmpty {
                            Text(t.why)
                                .font(Theme.TextStyle.micro)
                                .foregroundStyle(Color(Theme.faint))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        ForEach(t.missing, id: \.self) {
                            Text("Can't be used here: \($0)")
                                .font(Theme.TextStyle.micro)
                                .foregroundStyle(Color(Theme.danger))
                        }
                        Spacer(minLength: 0)
                    }
                    .multilineTextAlignment(.leading)
                    .modifier(CardLook(isOn: isOn))
                }
                .buttonStyle(.plain)
                .disabled(!t.missing.isEmpty)
                .opacity(t.missing.isEmpty ? 1 : 0.5)
                .accessibilityAddTraits(isOn ? .isSelected : [])
            }
        }
    }

    private func seatLine(role: String, value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.xs) {
            Text(role)
                .font(Theme.TextStyle.micro.weight(.semibold))
                .foregroundStyle(Color(Theme.ink))
            Text(value)
                .font(Theme.TextStyle.micro)
                .foregroundStyle(Color(Theme.muted))
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct CardLook: ViewModifier {
    var isOn = false
    var accentAmber = false
    @State private var isOver = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        content
            .padding(Theme.Space.lg)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background {
                ZStack {
                    shape.fill(Color(isOver && !isOn ? Theme.surfaceElevated : Theme.surface))
                    if isOn { shape.fill(Color(Theme.coralWash)) }
                }
            }
            .overlay(shape.strokeBorder(borderColor, lineWidth: isOn ? 1.5 : 1))
            .contentShape(shape)
            .onHover { isOver = $0 }
            .animation(Theme.transition(reduceMotion: reduceMotion), value: isOver)
    }

    private var borderColor: Color {
        if isOn { return Color(Theme.coral) }
        if accentAmber { return Color(Theme.amberBorder) }
        return Color(isOver ? Theme.borderStrong : Theme.border)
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
            Text(problem.isEmpty ? "Asking which models there are…" : problem)
                .font(Theme.TextStyle.callout)
                .foregroundStyle(Color(Theme.muted))
                .task { await readTeams() }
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
        if team.helpers.isEmpty {
            Text("No helpers. The leader works on its own.")
                .font(Theme.TextStyle.callout)
                .foregroundStyle(Color(Theme.muted))
        }
        Text("They start in \(((team.dir ?? project.root) as NSString).abbreviatingWithTildeInPath)\(team.trust == true ? " and may trust it" : "").")
            .font(Theme.TextStyle.caption)
            .foregroundStyle(Color(Theme.muted))
            .fixedSize(horizontal: false, vertical: true)
        Button("Change the team") { draft = team }
            .buttonStyle(PresenceSecondaryButtonStyle())
    }

    private func seat(_ title: String, _ s: Seat, agent: String?) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        return VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            HStack {
                Text(title.uppercased())
                    .font(Theme.TextStyle.sectionHeader)
                    .tracking(0.6)
                    .foregroundStyle(Color(Theme.faint))
                Spacer()
                if let agent {
                    Button("Agent: \(agent)") { actions.open(.agent(agent)) }
                        .buttonStyle(.plain)
                        .font(Theme.TextStyle.caption.weight(.medium))
                        .foregroundStyle(Color(Theme.ink))
                        .underline()
                }
            }
            Text(s.runsOn)
                .font(Theme.TextStyle.body.weight(.medium))
                .foregroundStyle(Color(Theme.ink))
            if !s.job.isEmpty {
                Text(s.job)
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
            }
        }
        .padding(Theme.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }

    @ViewBuilder
    private func editor(_ now: Team, _ team: Team, _ teams: Teams) -> some View {
        let fieldShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        TeamFields(team: Binding { draft ?? now } set: { draft = $0 }, teams: teams)
        FolderFields(dir: Binding { draft?.dir ?? "" } set: { draft?.dir = $0.isEmpty ? nil : $0 },
                     trust: Binding { draft?.trust ?? false } set: { draft?.trust = $0 }, hint: project.root)
        Text(lead.map { "\($0) hears about new helpers when it next looks at the project. A new leader starts only when this one has stopped." }
            ?? "This is who starts next.")
            .font(Theme.TextStyle.caption)
            .foregroundStyle(Color(Theme.muted))
            .fixedSize(horizontal: false, vertical: true)
        HStack(spacing: Theme.Space.sm) {
            PrimaryButton(title: "Save", isEnabled: !isBusy && !now.isSame(as: team)) {
                run {
                    let key = Stories.Key(root: project.root, id: project.card.id)
                    if await actions.act("team", BoardStore.TeamBody(root: project.root, id: project.card.id, team: now), then: [key]) != nil { draft = nil }
                }
            }
            Button("Cancel") { draft = nil }
                .buttonStyle(PresenceSecondaryButtonStyle())
        }
        PresenceDivider()
        HStack(spacing: Theme.Space.sm) {
            TextField("Template name", text: $name)
                .textFieldStyle(.plain)
                .font(Theme.TextStyle.body)
                .foregroundStyle(Color(Theme.ink))
                .padding(.horizontal, Theme.Space.sm + 2)
                .padding(.vertical, Theme.Space.xs + 1)
                .background(Color(Theme.fieldGround), in: fieldShape)
                .overlay(fieldShape.strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
            Button("Keep as a template") {
                run {
                    if await actions.act("template", BoardStore.TemplateBody(root: project.root, name: name.trimmed, team: now)) != nil { name = "" }
                }
            }
            .buttonStyle(PresenceSecondaryButtonStyle())
            .disabled(isBusy || name.trimmed.isEmpty)
        }
    }

    private func run(_ what: @escaping () async -> Void) {
        isBusy = true
        Task { await what(); isBusy = false }
    }
}
