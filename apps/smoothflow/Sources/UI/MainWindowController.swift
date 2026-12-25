import AppKit
import SwiftUI

/// Sidebar · center · rail. The rail is about what the center shows: a session's
/// pearl, or the messages, tasks and changes of the project or agent.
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
        w.backgroundColor = Theme.ground
        w.titlebarAppearsTransparent = true
        w.setFrameAutosaveName("SmoothFlow.main")
        w.minSize = NSSize(width: 900, height: 500)
        super.init(window: w)

        let sidebarHost = NSHostingController(rootView: FleetSidebar(store: app.store, app: app))
        sidebarHost.sizingOptions = []
        // Plain split item instead of `.sidebarWithViewController` so macOS vibrancy
        // never tints the warm Presence rail with desktop wallpaper colours.
        let sidebar = NSSplitViewItem(viewController: sidebarHost)
        sidebar.minimumThickness = Theme.Chrome.sidebarMinWidth
        sidebar.maximumThickness = 360
        sidebar.holdingPriority = .defaultHigh
        sidebar.canCollapse = true
        let main = NSSplitViewItem(viewController: center)
        main.minimumThickness = 420
        let pearlHost = NSHostingController(rootView: PearlRail(store: app.store, app: app))
        pearlHost.sizingOptions = []
        rail.pearl = pearlHost
        rail.board = NSHostingController(rootView: BoardPanel(subject: rail.subject, store: app.board, actions: app.boardActions))
        let railItem = NSSplitViewItem(viewController: rail)
        railItem.minimumThickness = Theme.Chrome.railMinWidth
        railItem.holdingPriority = .defaultHigh
        railItem.canCollapse = true
        splitVC.splitView.dividerStyle = .thin
        splitVC.addSplitViewItem(sidebar)
        splitVC.addSplitViewItem(main)
        splitVC.addSplitViewItem(railItem)
        w.contentViewController = splitVC
        if !w.setFrameUsingName("SmoothFlow.main") { w.setFrame(NSRect(x: 60, y: 120, width: 1320, height: 820), display: true) }
        if let screen = w.screen ?? .main { w.setFrame(Self.fitted(w.frame, in: screen.visibleFrame), display: true) }
    }

    /// The window whole on the screen: a small display, or one that was unplugged,
    /// must not leave the panel or the end of the list out of reach.
    static func fitted(_ frame: NSRect, in screen: NSRect) -> NSRect {
        let size = NSSize(width: min(frame.width, screen.width), height: min(frame.height, screen.height))
        return NSRect(x: min(max(frame.minX, screen.minX), screen.maxX - size.width),
                      y: min(max(frame.minY, screen.minY), screen.maxY - size.height),
                      width: size.width, height: size.height)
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
        switch shown {
        case .home, .pearls, .new: item.isCollapsed = true
        case let .team(place): rail.show(place)
        case let .agent(name): rail.show(.agent(name))
        case .session: rail.showPearl()
        }
        guard shown != .home, shown != .pearls, shown != .new else { return }
        // A chat needs more room than a list of facts.
        item.minimumThickness = shown == .session ? Theme.Chrome.railMinWidth : Theme.Chrome.boardRailMinWidth
        item.isCollapsed = isRailOff
    }
    func toggleSidebar() { splitVC.splitViewItems.first?.animator().isCollapsed.toggle() }
}

@MainActor
final class RailViewController: NSViewController {
    var pearl: NSViewController?
    var board: NSHostingController<BoardPanel>?
    let subject = BoardPanel.Subject()

    override func loadView() { view = ThemedView(fill: Theme.panelGround) }

    override func viewDidLoad() {
        super.viewDidLoad()
        // The divider decides how wide it is, not the text in it.
        board?.sizingOptions = []
        for child in [pearl, board].compactMap({ $0 }) {
            addChild(child)
            let v = child.view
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
        subject.place = nil
        board?.view.isHidden = true
        pearl?.view.isHidden = false
    }

    func show(_ place: BoardPlace) {
        subject.place = place
        board?.view.isHidden = false
        pearl?.view.isHidden = true
    }
}
