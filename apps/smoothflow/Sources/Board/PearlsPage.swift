import SwiftUI

/// Every pearl on this machine as a place to fly through (SMOODEV-4313).
struct PearlsPage: View {
    @ObservedObject var store: BoardStore
    let actions: BoardActions
    let leave: () -> Void
    @State private var space: Space?
    @State private var problem: String?
    @State private var opened: Opened?
    @Environment(\.colorScheme) private var scheme

    private struct Space { var layout: SpaceLayout; var roots: [String: String] }

    struct Opened: Identifiable, Equatable {
        var pearl: Pearl
        var root: String
        var id: String { pearl.id }
    }

    /// Flying out from the middle is for the first look, not for every visit.
    @MainActor private static var hasBeenSeen = false

    var body: some View {
        ZStack {
            Look.Palette.forScheme(scheme).ground
            if let space {
                SpaceView(layout: space.layout, playEntrance: !Self.hasBeenSeen, onOpen: { open($0, in: space) }, onClose: leave)
                    .onDisappear { Self.hasBeenSeen = true }
            } else {
                Text(problem ?? "Reading your pearls…")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .accessibilityIdentifier("pearls.note")
            }
        }
        .task { await load() }
        .sheet(item: $opened) { PearlSheet(opened: $0, store: store, actions: actions) { opened = nil } }
    }

    private func load() async {
        while !Task.isCancelled, space == nil {
            switch await store.graph() {
            case let .success(data):
                guard !data.pearls.isEmpty else { problem = "No pearls yet. They show up here as agents work."; break }
                let asking = store.board?.askingPearls ?? []
                let layout = await Task.detached { SpaceLayout.build(from: data, needsYou: asking) }.value
                space = Space(layout: layout, roots: data.roots)
                return
            case let .failure(said):
                problem = said.text
            }
            try? await Task.sleep(for: .seconds(3))
        }
    }

    private func open(_ id: String, in space: Space) {
        if let place = store.board?.place(ofPearl: id) { return actions.open(place) }
        guard let i = space.layout.indexById[id] else { return }
        let pearl = space.layout.pearls[i].pearl
        opened = Opened(pearl: pearl, root: space.roots[pearl.project] ?? "")
    }
}

extension SpaceData {
    /// Where each project's folder is.
    var roots: [String: String] {
        Dictionary((projects ?? []).compactMap { p in p.path.map { (p.name, $0) } }, uniquingKeysWith: { a, _ in a })
    }
}

extension Board {
    /// Pearls whose agent waits for the person.
    var askingPearls: Set<String> {
        Set(repos.flatMap(\.cards).filter { $0.who?.isLive == true && $0.who?.needsYou == true }.map(\.id))
    }

    /// Where a pearl is on screen already: a project is a tab, and a task that
    /// somebody runs is in its agent's.
    func place(ofPearl id: String) -> BoardPlace? {
        for repo in repos {
            guard let card = repo.cards.first(where: { $0.id == id }) else { continue }
            if card.kind == "project" { return .project(root: repo.root, id: id) }
            return card.who.flatMap { $0.isLive ? home(of: $0.name) : nil }
        }
        return nil
    }
}

/// One pearl nobody is on: what it is about, what happened, and a way to start.
private struct PearlSheet: View {
    let opened: PearlsPage.Opened
    @ObservedObject var store: BoardStore
    let actions: BoardActions
    let close: () -> Void

    private var key: Stories.Key { .init(root: opened.root, id: opened.id) }

    var body: some View {
        let pearl = opened.pearl
        let story = store.stories.known[key]
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: Theme.Space.sm) {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    Text(WorkName.of(pearl.title))
                        .font(Theme.TextStyle.cardTitle)
                        .foregroundStyle(Color(Theme.ink))
                        .fixedSize(horizontal: false, vertical: true)
                    Text([pearl.project, pearl.id, pearl.status == .closed ? "finished" : pearl.status == .open ? "open" : "in progress"].joined(separator: " · "))
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .textSelection(.enabled)
                }
                Spacer(minLength: Theme.Space.md)
                Button("Done", action: close)
                    .keyboardShortcut(.cancelAction)
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .accessibilityIdentifier("pearl.done")
            }
            .padding(Theme.Space.lg)
            PresenceDivider()
            StoryLog(about: story?.about ?? "", lines: story?.lines ?? (store.stories.problem == nil ? nil : [])) {
                if story == nil, let problem = store.stories.problem {
                    Text(problem).font(Theme.TextStyle.callout).foregroundStyle(Color(Theme.muted))
                }
            }
            if pearl.isLive {
                PresenceDivider()
                Composer(crew: [], actions: actions, draftId: "start:\(pearl.id)", start: "Anything it should know? Or just: go", begin: { said, on in
                    let isStarted = await actions.act("start", BoardStore.StartBody(root: opened.root, id: pearl.id, said: said, on: on), then: [key]) != nil
                    if isStarted { close() }
                    return isStarted
                })
                .padding(Theme.Space.md)
            }
        }
        .frame(width: 560, height: 560)
        .background(Color(Theme.ground))
        .overlay(alignment: .top) { NoticeBar(actions: actions) }
        .task { await store.follow(key) }
    }
}
