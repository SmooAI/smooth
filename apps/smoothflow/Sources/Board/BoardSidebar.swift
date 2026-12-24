import SwiftUI

/// Projects and their agents, above the sessions. Every row is a click on one
/// agent or on the whole team.
struct BoardSidebar: View {
    @ObservedObject var store: BoardStore
    @ObservedObject var app: AppController
    var rename: (Renaming) -> Void
    @State private var showsAll = false
    @AppStorage("sidebar.alone") private var showsAlone = true

    var body: some View {
        Section("Projects") {
            row(id: "home", isOn: app.shown == .home) { app.showBoard(.home) } label: {
                Image(systemName: "house").frame(width: 12).foregroundStyle(Color(Theme.muted))
                Text("Overview")
                Spacer()
                if waiting > 0 {
                    Text("Needs you · \(waiting)").font(.caption.bold()).foregroundStyle(Color(Theme.amber))
                }
            }
            ForEach(listed) { p in
                row(id: "project.\(p.card.id)", isOn: app.shown == .team(p.place)) { app.open(p.place) } label: {
                    Glyph(p.needsYou ? .ask : p.isWorking ? .on : .quiet)
                    Text(p.title).fontWeight(.medium).lineLimit(1).help("\(p.card.title) · \(p.card.id)")
                    Spacer()
                    if p.crew.count > 1 { Text("\(p.crew.count)").font(.caption).foregroundStyle(Color(Theme.muted)) }
                }
                .contextMenu {
                    Button("Rename…") { rename(Renaming(name: p.title) { name in if let name { Task { await store.rename(p.place, to: name) } } }) }
                }
                ForEach(p.crew) { a in agent(a, note: a.name == p.lead ? "leads" : a.ago).padding(.leading, 16) }
            }
            if listed.count < open.count {
                row(id: "more", isOn: false) { showsAll = true } label: {
                    Text("\(open.count - listed.count) more, nobody on them").font(.caption).foregroundStyle(Color(Theme.muted)).padding(.leading, 20)
                }
            }
            row(id: "new", isOn: app.shown == .new) { app.showBoard(.new) } label: {
                Image(systemName: "plus").frame(width: 12).foregroundStyle(Color(Theme.muted))
                Text("New project…")
            }
            if let problem = store.problem {
                Text(problem).font(.caption).foregroundStyle(Color(Theme.muted)).accessibilityIdentifier("board.problem")
            }
        }
        if let alone = store.board?.alone, !alone.isEmpty {
            Section("On their own", isExpanded: $showsAlone) {
                ForEach(alone) { a in agent(a, note: a.ago) }
            }
        }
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
        row(id: "agent.\(a.name)", isOn: app.shown == .agent(a.name)) { app.open(agent: a.name) } label: {
            Glyph(a.needsYou ? .ask : a.isWorking ? .on : .quiet)
            Text(a.name).lineLimit(1)
            Spacer()
            Text(a.needsYou ? "asks you" : note).font(.caption).foregroundStyle(Color(a.needsYou ? Theme.amber : Theme.muted))
        }
        .help([a.harnessName, a.summary].filter { !$0.isEmpty }.joined(separator: " · "))
    }

    /// A button, not a list selection: a click on the open project is how
    /// everybody comes back on screen.
    private func row(id: String, isOn: Bool, action: @escaping () -> Void, @ViewBuilder label: () -> some View) -> some View {
        Button(action: action) {
            HStack(spacing: 8, content: label).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .listRowBackground(RoundedRectangle(cornerRadius: 6).fill(isOn ? Color.primary.opacity(0.1) : .clear).padding(.horizontal, 10))
        .accessibilityIdentifier("board.\(id)")
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    /// Shape says it too, for people who can't tell the colours apart.
    struct Glyph: View {
        enum State { case ask, on, quiet }
        let state: State
        init(_ state: State) { self.state = state }

        var body: some View {
            Text(state == .ask ? "◆" : state == .on ? "●" : "○")
                .font(.system(size: 10))
                .foregroundStyle(Color(state == .ask ? Theme.amber : state == .on ? Theme.teal : Theme.faint))
                .frame(width: 12)
                .accessibilityHidden(true)
        }
    }
}
