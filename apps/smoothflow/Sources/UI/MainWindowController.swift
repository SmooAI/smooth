import AppKit
import SwiftUI

/// Sidebar · center · rail. The rail is about what the center shows: a session's
/// pearl, or the page of the agent or project.
@MainActor
final class MainWindowController: NSWindowController {
    let center: CenterViewController
    private let splitVC = NSSplitViewController()
    private let rail = RailViewController()
    /// Hidden by the person, whatever the center shows.
    private var isRailOff = false

    init(app: AppController) {
        center = CenterViewController(app: app)
        let w = BrowserSafeWindow(contentRect: NSRect(x: 0, y: 0, width: 1320, height: 820),
                         styleMask: [.titled, .closable, .miniaturizable, .resizable],
                         backing: .buffered, defer: false)
        w.title = "SmoothFlow"
        w.titlebarAppearsTransparent = false
        w.setFrameAutosaveName("SmoothFlow.main")
        w.minSize = NSSize(width: 900, height: 500)
        super.init(window: w)

        let sidebar = NSSplitViewItem(sidebarWithViewController: NSHostingController(rootView: FleetSidebar(store: app.store, app: app)))
        sidebar.minimumThickness = 220
        sidebar.canCollapse = true
        let main = NSSplitViewItem(viewController: center)
        main.minimumThickness = 420
        rail.pearl = NSHostingController(rootView: PearlRail(store: app.store, app: app))
        rail.page.onOpen = { [weak app] in app?.open($0) }
        let railItem = NSSplitViewItem(viewController: rail)
        railItem.minimumThickness = 240
        railItem.canCollapse = true
        splitVC.addSplitViewItem(sidebar)
        splitVC.addSplitViewItem(main)
        splitVC.addSplitViewItem(railItem)
        w.contentViewController = splitVC
        if !w.setFrameUsingName("SmoothFlow.main") { w.setFrame(NSRect(x: 60, y: 120, width: 1320, height: 820), display: true) }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    func toggleRail() {
        guard let item = splitVC.splitViewItems.last else { return }
        isRailOff = !item.isCollapsed
        item.animator().isCollapsed.toggle()
    }

    func showBeside(_ shown: AppController.Shown) {
        guard let item = splitVC.splitViewItems.last else { return }
        let address = center.app.client.address
        switch shown {
        case .home, .new: item.isCollapsed = true
        case let .team(place): rail.show(place, at: address)
        case let .agent(name): rail.show(.agent(name), at: address)
        case .session: rail.showPearl()
        }
        guard shown != .home, shown != .new else { return }
        // A chat needs more room than a list of facts.
        item.minimumThickness = shown == .session ? 240 : 340
        item.isCollapsed = isRailOff
    }
    func toggleSidebar() { splitVC.splitViewItems.first?.animator().isCollapsed.toggle() }
}

@MainActor
final class RailViewController: NSViewController {
    var pearl: NSViewController?
    let page = BoardWebView(.beside)

    override func loadView() { view = NSView() }

    override func viewDidLoad() {
        super.viewDidLoad()
        if let pearl { addChild(pearl) }
        for v in [pearl?.view, page].compactMap({ $0 }) {
            v.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(v)
            NSLayoutConstraint.activate([
                v.leadingAnchor.constraint(equalTo: view.leadingAnchor), v.trailingAnchor.constraint(equalTo: view.trailingAnchor),
                v.topAnchor.constraint(equalTo: view.topAnchor), v.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            ])
        }
        showPearl()
    }

    func showPearl() {
        page.isHidden = true
        pearl?.view.isHidden = false
    }

    func show(_ place: BoardPlace, at address: DaemonAddress.Endpoint?) {
        page.isHidden = false
        pearl?.view.isHidden = true
        page.show(hash: place.hash, at: address)
    }
}
