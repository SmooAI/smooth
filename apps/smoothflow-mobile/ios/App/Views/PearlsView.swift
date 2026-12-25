import SwiftUI

/// A pearl that isn't on the board: nobody is on it, or it is finished.
struct LoosePearl: Hashable {
    var root, id, title: String
    var isFinished: Bool
}

/// Every pearl on the Mac as a place to fly through, with the Mac app's own view.
struct PearlsView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme
    let board: BoardStore
    let open: (HomeRoute) -> Void
    @State private var space: Space?
    @State private var problem: String?

    private struct Space { var layout: SpaceLayout; var roots: [String: String] }

    /// Flying out from the middle is for the first look, not for every visit.
    @MainActor private static var hasBeenSeen = false

    var body: some View {
        ZStack {
            Look.Palette.forScheme(scheme).ground.ignoresSafeArea()
            if let space {
                SpaceView(layout: space.layout, playEntrance: !Self.hasBeenSeen, onOpen: { show($0, in: space) }, onClose: { dismiss() })
                    .onDisappear { Self.hasBeenSeen = true }
            } else {
                VStack(spacing: FlowTheme.Space.lg) {
                    Text(problem ?? "Reading your pearls…")
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.muted)
                        .multilineTextAlignment(.center)
                        .accessibilityIdentifier("pearls.note")
                    Button("Done") { dismiss() }
                        .font(FlowTheme.TextStyle.label)
                        .foregroundStyle(FlowTheme.ink)
                        .frame(minWidth: FlowTheme.touchTarget, minHeight: FlowTheme.touchTarget)
                }
                .padding(FlowTheme.Space.lg)
            }
        }
        .toolbar(.hidden, for: .navigationBar)
        .task { await load() }
    }

    private func load() async {
        while !Task.isCancelled, space == nil {
            switch await board.graph() {
            case let .success(data) where data.pearls.isEmpty:
                problem = "No pearls yet. They show up here as agents work."
            case let .success(data):
                let asking = board.board?.askingPearls ?? []
                let layout = await Task.detached { SpaceLayout.build(from: data, needsYou: asking) }.value
                space = Space(layout: layout, roots: data.roots)
                return
            case let .failure(said):
                problem = said.text
            }
            try? await Task.sleep(for: .seconds(5))
        }
    }

    private func show(_ id: String, in space: Space) {
        switch board.board?.place(ofPearl: id) {
        case let .project(root, id): return open(.project(root: root, id: id))
        case let .agent(name): return open(.agent(name: name))
        case nil: break
        }
        guard let i = space.layout.indexById[id] else { return }
        let pearl = space.layout.pearls[i].pearl
        open(.pearl(LoosePearl(root: space.roots[pearl.project] ?? "", id: id, title: pearl.title, isFinished: pearl.status == .closed)))
    }
}
