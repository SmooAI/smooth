import SwiftUI

/// Projects and their agents, above the sessions. Every row is a click on one
/// agent or on the whole team.
struct BoardSidebar: View {
    @ObservedObject var store: BoardStore
    @ObservedObject var app: AppController
    var rename: (Renaming) -> Void
    @State private var showsAll = false
    @AppStorage("sidebar.alone") private var showsAlone = true
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            sectionTitle("Projects")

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

            ForEach(listed) { p in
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
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(p.crew) { a in agent(a, note: a.name == p.lead ? "leads" : a.ago) }
                    }
                    .padding(.leading, Theme.Space.md)
                    .overlay(alignment: .leading) {
                        Rectangle()
                            .fill(Color(Theme.border))
                            .frame(width: 1)
                            .padding(.leading, Theme.Space.md - 1)
                            .padding(.vertical, Theme.Space.xxs)
                    }
                }
            }

            if listed.count < open.count {
                row(id: "more", isOn: false) { showsAll = true } label: {
                    Text("\(open.count - listed.count) more, nobody on them")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.faint))
                        .padding(.leading, Theme.Space.lg)
                }
            }

            row(id: "new", isOn: app.shown == .new) { app.showBoard(.new) } label: {
                Image(systemName: "plus")
                    .font(Theme.TextStyle.caption)
                    .frame(width: 14)
                    .foregroundStyle(Color(app.shown == .new ? Theme.ink : Theme.muted))
                Text("New project…")
                    .font(Theme.TextStyle.callout.weight(app.shown == .new ? .medium : .regular))
                    .foregroundStyle(Color(app.shown == .new ? Theme.ink : Theme.muted))
            }

            if let problem = store.problem {
                Text(problem)
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                    .padding(.horizontal, Theme.Space.sm)
                    .padding(.vertical, Theme.Space.xxs)
                    .accessibilityIdentifier("board.problem")
            }

            if let alone = store.board?.alone, !alone.isEmpty {
                Button {
                    withAnimation(Theme.transition(reduceMotion: reduceMotion)) { showsAlone.toggle() }
                } label: {
                    HStack(spacing: Theme.Space.xxs) {
                        Image(systemName: showsAlone ? "chevron.down" : "chevron.right")
                            .font(.system(size: 8.5, weight: .semibold))
                            .frame(width: 10)
                        Text("ON THEIR OWN")
                            .font(Theme.TextStyle.sectionHeader)
                            .tracking(0.7)
                        Spacer()
                    }
                    .foregroundStyle(Color(Theme.faint))
                    .padding(.horizontal, Theme.Space.sm)
                    .padding(.top, Theme.Space.md)
                    .padding(.bottom, Theme.Space.xxs)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)

                if showsAlone {
                    ForEach(alone) { a in agent(a, note: a.ago) }
                }
            }
        }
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

    /// Finished ones are in the overview.
    private var open: [Project] { store.board?.projects.filter { !$0.card.isDone } ?? [] }

    private var listed: [Project] {
        if showsAll { return open }
        var opened: BoardPlace?
        if case let .team(place) = app.shown { opened = place }
        return Project.worthListing(open, opened: opened)
    }

    private func agent(_ a: Agent, note: String) -> some View {
        let isOn = app.shown == .agent(a.name)
        return row(id: "agent.\(a.name)", isOn: isOn, accentAmber: a.needsYou) { app.open(agent: a.name) } label: {
            StateGlyph(a.needsYou ? .ask : a.isWorking ? .on : .quiet)
            Text(a.name)
                .font(Theme.TextStyle.callout.weight(isOn || a.needsYou ? .medium : .regular))
                .foregroundStyle(Color(isOn ? Theme.ink : Theme.muted))
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: Theme.Space.xs)
            Text(a.needsYou ? "asks you" : note)
                .font(Theme.TextStyle.micro.weight(a.needsYou ? .semibold : .regular))
                .foregroundStyle(Color(a.needsYou ? Theme.amber : Theme.faint))
                .monospacedDigit()
                .fixedSize()
        }
        .help([a.harnessName, a.summary].filter { !$0.isEmpty }.joined(separator: " · "))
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
