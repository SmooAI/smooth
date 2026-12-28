import SwiftUI

/// Projects and their agents, above the sessions. Every row is a click on one
/// agent or on the whole team.
struct BoardSidebar: View {
    @ObservedObject var store: BoardStore
    @ObservedObject var app: AppController
    @State private var showsEarlier = false
    /// Harness sessions that have a row of their own below.
    var shownSessions: Set<String> = []
    /// The terminals split off from an agent, and how one looks.
    var terminals: [String: [Session]] = [:]
    var terminal: (Session) -> AnyView = { _ in AnyView(EmptyView()) }
    var rename: (Renaming) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            sectionTitle("Projects")

            PrimaryButton(title: "Start", symbol: "plus", isWide: true) { app.startNew() }
                .help("Start something new (\(app.keymap.chord(for: .newProject)?.display ?? "no shortcut"))")
                .accessibilityIdentifier("board.start")
                .padding(.bottom, Theme.Space.sm)

            row(id: "home", isOn: app.shown == .home) { app.showBoard(.home) } label: {
                Image(systemName: "house")
                    .font(Theme.TextStyle.caption)
                    .frame(width: 14)
                    .foregroundStyle(Color(app.shown == .home ? Theme.ink : Theme.muted))
                Text("Overview")
                    .font(Theme.TextStyle.body.weight(app.shown == .home ? .semibold : .medium))
                    .foregroundStyle(Color(Theme.ink))
                Spacer(minLength: Theme.Space.xs)
                if waiting > 0 {
                    Text("Needs you · \(waiting)")
                        .font(Theme.TextStyle.micro.weight(.semibold))
                        .foregroundStyle(Color(Theme.amber))
                        .padding(.horizontal, Theme.Space.xs + 1)
                        .padding(.vertical, 2)
                        .background(Color(Theme.amberWash), in: Capsule())
                        .overlay(Capsule().strokeBorder(Color(Theme.amberBorder), lineWidth: 1))
                }
            }

            row(id: "search", isOn: false) { app.search() } label: {
                Image(systemName: "magnifyingglass")
                    .font(Theme.TextStyle.caption)
                    .frame(width: 14)
                    .foregroundStyle(Color(Theme.muted))
                Text("Search")
                    .font(Theme.TextStyle.body.weight(.medium))
                    .foregroundStyle(Color(Theme.ink))
                Spacer(minLength: Theme.Space.xs)
                if let chord = app.keymap.chord(for: .commandPalette) {
                    Text(chord.display).font(Theme.TextStyle.micro).foregroundStyle(Color(Theme.faint))
                }
            }

            row(id: "pearls", isOn: app.shown == .pearls) { app.showBoard(.pearls) } label: {
                Image(systemName: "circle.hexagongrid")
                    .font(Theme.TextStyle.caption)
                    .frame(width: 14)
                    .foregroundStyle(Color(app.shown == .pearls ? Theme.ink : Theme.muted))
                Text("Pearls")
                    .font(Theme.TextStyle.body.weight(app.shown == .pearls ? .semibold : .medium))
                    .foregroundStyle(Color(Theme.ink))
                Spacer(minLength: Theme.Space.xs)
            }

            ForEach(store.board?.work(shown: shownSessions, opened: opened) ?? []) { item in
                switch item {
                case let .project(p): project(p)
                case let .agent(a, folder, helpers):
                    agent(a, note: folder ?? a.ago)
                    if !helpers.isEmpty { below { ForEach(helpers) { h in agent(h, note: h.ago) } } }
                case let .folder(f): folder(f)
                }
            }

            let earlier = store.board?.earlierAgents(shown: shownSessions) ?? []
            if !earlier.isEmpty {
                row(id: "earlier", isOn: false) { showsEarlier.toggle() } label: {
                    Image(systemName: showsEarlier ? "chevron.down" : "chevron.right")
                        .font(Theme.TextStyle.micro)
                        .frame(width: 14)
                    Text("Closed earlier")
                        .font(Theme.TextStyle.callout)
                    Spacer(minLength: Theme.Space.xs)
                    Text("\(earlier.count)")
                        .font(Theme.TextStyle.micro)
                        .monospacedDigit()
                }
                .foregroundStyle(Color(Theme.muted))
                if showsEarlier { ForEach(earlier) { agent($0, note: $0.ago) } }
            }

            if let problem = store.problem {
                Text(problem)
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                    .padding(.horizontal, Theme.Space.sm)
                    .padding(.vertical, Theme.Space.xxs)
                    .accessibilityIdentifier("board.problem")
            }

        }
    }

    /// A folder worked in lately with no project and nobody there now.
    private func folder(_ f: Folder) -> some View {
        row(id: "folder.\(f.name)", isOn: app.shown == .folder(f.root)) { app.showBoard(.folder(f.root)) } label: {
            Image(systemName: "folder")
                .font(Theme.TextStyle.caption)
                .frame(width: 14)
                .foregroundStyle(Color(Theme.muted))
            Text(f.name)
                .font(Theme.TextStyle.callout)
                .foregroundStyle(Color(Theme.muted))
                .lineLimit(1)
            Spacer(minLength: Theme.Space.xs)
            Text(f.lastActive())
                .font(Theme.TextStyle.micro)
                .foregroundStyle(Color(Theme.faint))
                .fixedSize()
        }
        .help(f.root)
    }

    @ViewBuilder
    private func project(_ p: Project) -> some View {
        let projectSelected = app.shown == .team(p.place)
        row(id: "project.\(p.card.id)", isOn: projectSelected, accentAmber: p.needsYou) { app.open(p.place) } label: {
            HStack(alignment: .top, spacing: Theme.Space.sm) {
                StateGlyph(p.needsYou ? .ask : p.isWorking ? .on : .quiet)
                    .padding(.top, 3)
                Text(p.title)
                    .font(Theme.TextStyle.body.weight(projectSelected ? .semibold : .medium))
                    .foregroundStyle(Color(Theme.ink))
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
                    .help("\(p.card.title) · \(p.card.id)")
                Spacer(minLength: Theme.Space.xxs)
                if p.crew.count > 1 {
                    Text("\(p.crew.count)")
                        .font(Theme.TextStyle.micro.monospacedDigit())
                        .foregroundStyle(Color(Theme.muted))
                        .padding(.horizontal, Theme.Space.xs)
                        .padding(.vertical, 1)
                        .background(Color(Theme.surfaceElevated), in: Capsule())
                        .padding(.top, 1)
                }
            }
        }
        .contextMenu {
            Button("Rename…") { rename(Renaming(name: p.title) { name in if let name { Task { await store.rename(p.place, to: name) } } }) }
        }

        if !p.crew.isEmpty {
            below { ForEach(p.crew) { a in agent(a, note: a.name == p.lead ? "leads" : a.ago) } }
        }
    }

    /// Who belongs to the row above.
    private func below(@ViewBuilder _ rows: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 2, content: rows)
            .padding(.leading, Theme.Space.md)
            .overlay(alignment: .leading) {
                Rectangle()
                    .fill(Color(Theme.border))
                    .frame(width: 1)
                    .padding(.leading, Theme.Space.md - 1)
                    .padding(.vertical, Theme.Space.xxs)
            }
    }

    private var opened: BoardPlace? {
        if case let .team(place) = app.shown { return place }
        return nil
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title.uppercased())
            .font(Theme.TextStyle.sectionHeader)
            .tracking(0.7)
            .foregroundStyle(Color(Theme.faint))
            .padding(.horizontal, Theme.Space.sm)
            .padding(.top, Theme.Space.xs)
            .padding(.bottom, Theme.Space.xxs)
    }

    private var waiting: Int { store.board?.agents.filter(\.needsYou).count ?? 0 }

    @ViewBuilder
    private func agent(_ a: Agent, note: String) -> some View {
        if a.isLive {
            running(a, note: note)
            if let mine = terminals[a.name] { below { ForEach(mine) { terminal($0) } } }
        } else {
            // Beside the row, not in it: a button inside a button never gets the click.
            HStack(spacing: Theme.Space.xxs) {
                running(a, note: a.ago)
                ResumeButton(agent: a, actions: app.boardActions)
                    .buttonStyle(.plain)
                    .font(Theme.TextStyle.micro.weight(.semibold))
                    .foregroundStyle(Color(Theme.ink))
                    .padding(.horizontal, Theme.Space.sm)
                    .padding(.vertical, Theme.Space.xxs)
                    .background(Color(Theme.surfaceElevated), in: Capsule())
                    .overlay(Capsule().strokeBorder(Color(Theme.border), lineWidth: 1))
                    .padding(.trailing, Theme.Space.xs)
            }
        }
    }

    private func running(_ a: Agent, note: String) -> some View {
        let isOn = app.shown == .agent(a.name) && app.shownChild == nil
        return row(id: "agent.\(a.name)", isOn: isOn, accentAmber: a.needsYou) { app.open(agent: a.name) } label: {
            StateGlyph(!a.isLive ? .done : a.needsYou ? .ask : a.isWorking ? .on : .quiet)
            VStack(alignment: .leading, spacing: 1) {
                Text(a.name)
                    .font(Theme.TextStyle.callout.weight(isOn || a.needsYou ? .medium : .regular))
                    .foregroundStyle(Color(isOn ? Theme.ink : Theme.muted))
                Text(a.runsOn)
                    .font(Theme.TextStyle.micro)
                    .foregroundStyle(Color(Theme.faint))
            }
            .lineLimit(1)
            .truncationMode(.tail)
            Spacer(minLength: Theme.Space.xs)
            Text(a.needsYou ? "asks you" : note)
                .font(Theme.TextStyle.micro.weight(a.needsYou ? .semibold : .regular))
                .foregroundStyle(Color(a.needsYou ? Theme.amber : Theme.faint))
                .monospacedDigit()
                .fixedSize()
        }
        .help([a.runsOn, a.isLive ? "" : a.doing, a.summary].filter { !$0.isEmpty }.joined(separator: " · "))
    }

    /// A button, not a list selection: a click on the open project is how
    /// everybody comes back on screen.
    private func row(id: String, isOn: Bool, accentAmber: Bool = false, action: @escaping () -> Void, @ViewBuilder label: @escaping () -> some View) -> some View {
        BoardSidebarRow(id: id, isOn: isOn, accentAmber: accentAmber, action: action, label: label)
    }
}

private struct BoardSidebarRow<Label: View>: View {
    let id: String
    let isOn: Bool
    var accentAmber = false
    let action: () -> Void
    @ViewBuilder let label: () -> Label
    @State private var isHovered = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        Button(action: action) {
            HStack(spacing: Theme.Space.sm, content: label)
                .padding(.horizontal, Theme.Space.sm + 2)
                .padding(.vertical, Theme.Space.xs + 1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(isOn ? Color(Theme.selection) : isHovered ? Color(Theme.hover) : .clear, in: shape)
        .overlay(shape.strokeBorder(isOn ? Color(Theme.border) : .clear, lineWidth: 1))
        .overlay(alignment: .leading) {
            if accentAmber && !isOn {
                Capsule()
                    .fill(Color(Theme.amber))
                    .frame(width: 2.5)
                    .padding(.vertical, Theme.Space.xs)
            }
        }
        .onHover { isHovered = $0 }
        .animation(Theme.transition(reduceMotion: reduceMotion), value: isHovered)
        .accessibilityIdentifier("board.\(id)")
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}
