import AppKit
import SwiftUI

/// The small card under System Settings: the app to add, ready to drag into
/// macOS's list. It follows the Settings window, and says when it is done.
@MainActor
final class PermissionCard {
    private let permissions: Permissions
    private let model = Model()
    private var panel: NSPanel?
    private var following: Timer?
    private var ticks = 0
    private var hasSeenSettings = false

    final class Model: ObservableObject {
        @Published var kind: PermissionKind = .seeScreen
        @Published var isDone = false
    }

    init(permissions: Permissions) { self.permissions = permissions }

    static let size = NSSize(width: 440, height: 116)
    private static let interval = 0.1

    func show(_ kind: PermissionKind) {
        close()
        model.kind = kind
        model.isDone = false
        ticks = 0
        hasSeenSettings = false
        let panel = NSPanel(contentRect: NSRect(origin: .zero, size: Self.size), styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.level = .floating
        panel.hidesOnDeactivate = false
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        panel.contentView = FirstClickHostingView(rootView: PermissionCardView(model: model, ask: { [weak self] in self?.permissions.askMacOS(kind) }, close: { [weak self] in self?.close() }))
        self.panel = panel
        following = Timer.scheduledTimer(withTimeInterval: Self.interval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.follow() }
        }
    }

    func close() {
        following?.invalidate()
        following = nil
        panel?.orderOut(nil)
        panel = nil
    }

    private func follow() {
        guard let panel else { return }
        ticks += 1
        if let settings = Self.settingsWindow() {
            hasSeenSettings = true
            let place = Self.place(under: settings, on: NSScreen.screens.map(\.visibleFrame))
            if panel.frame.origin != place { panel.setFrameOrigin(place) }
            if !panel.isVisible { panel.orderFrontRegardless() }
        } else if hasSeenSettings || ticks > Int(20 / Self.interval) {
            // Closed, or it never came.
            return close()
        }
        if !model.isDone, ticks % Int(1 / Self.interval) == 0 {
            permissions.refresh()
            if permissions.status[model.kind] == .granted { finish() }
        }
    }

    private func finish() {
        model.isDone = true
        Task {
            try? await Task.sleep(for: .seconds(2))
            guard model.isDone else { return }
            close()
        }
    }

    /// The Settings window in AppKit's coordinates. Positions and owners of
    /// windows need no permission.
    private static func settingsWindow() -> NSRect? {
        let owners = Set(NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.systempreferences").map(\.processIdentifier))
        guard !owners.isEmpty, let main = NSScreen.screens.first,
              let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else { return nil }
        return largest(windows, of: owners, mainHeight: main.frame.height)
    }

    nonisolated static func largest(_ windows: [[String: Any]], of owners: Set<pid_t>, mainHeight: CGFloat) -> NSRect? {
        windows.compactMap { w -> NSRect? in
            guard let pid = w[kCGWindowOwnerPID as String] as? pid_t, owners.contains(pid), w[kCGWindowLayer as String] as? Int == 0,
                  let bounds = w[kCGWindowBounds as String] as? [String: Any], let r = CGRect(dictionaryRepresentation: bounds as CFDictionary),
                  r.width > 300, r.height > 200 else { return nil }
            // Counted from the top of the main display there, from its bottom here.
            return NSRect(x: r.minX, y: mainHeight - r.maxY, width: r.width, height: r.height)
        }.max { $0.width * $0.height < $1.width * $1.height }
    }

    /// Under the window, or over its lower edge when there is no room.
    nonisolated static func place(under window: NSRect, on screens: [NSRect], size: NSSize = size) -> NSPoint {
        func shared(_ r: NSRect) -> CGFloat { let i = r.intersection(window); return i.isNull ? 0 : i.width * i.height }
        let screen = screens.max { shared($0) < shared($1) } ?? window
        var p = NSPoint(x: window.midX - size.width / 2, y: window.minY - size.height - 10)
        if p.y < screen.minY { p.y = max(window.minY, screen.minY) + 12 }
        p.x = max(screen.minX + 8, min(p.x, screen.maxX - size.width - 8))
        return p
    }
}

/// The card works with the first click, while System Settings stays in front.
private final class FirstClickHostingView<V: View>: NSHostingView<V> {
    override func acceptsFirstMouse(for _: NSEvent?) -> Bool { true }
}

struct PermissionCardView: View {
    @ObservedObject var model: PermissionCard.Model
    let ask: () -> Void
    let close: () -> Void

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.xl, style: .continuous)
        let holder = model.kind.holder
        HStack(spacing: Theme.Space.md) {
            if model.isDone {
                StateIndicator(kind: .on)
                Text("\(holder.name) is on.").font(Theme.TextStyle.cardTitle).foregroundStyle(Color(Theme.ink))
                Spacer(minLength: 0)
            } else {
                Group {
                    if model.kind.takesDrop {
                        AppDragTile(app: holder.url).help("Drag into the list")
                    } else {
                        Image(nsImage: NSWorkspace.shared.icon(forFile: holder.url.path)).resizable()
                    }
                }
                .frame(width: 60, height: 60)
                VStack(alignment: .leading, spacing: 3) {
                    Text(model.kind.takesDrop ? "Drag \(holder.name) into the list above" : "Switch on \(holder.name) in the list above")
                        .font(Theme.TextStyle.cardTitle)
                        .foregroundStyle(Color(Theme.ink))
                    Text(model.kind.takesDrop ? "Already in the list? Just switch it on." : "Not in the list? Click + there and choose it.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                    if model.kind != .fullDiskAccess {
                        Button("Not working? Let macOS ask", action: ask)
                            .buttonStyle(.link)
                            .font(Theme.TextStyle.caption)
                    }
                }
                Spacer(minLength: 0)
                Button(action: close) { Image(systemName: "xmark").foregroundStyle(Color(Theme.muted)) }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Close")
                    .frame(maxHeight: .infinity, alignment: .top)
            }
        }
        .padding(Theme.Space.lg)
        .frame(width: PermissionCard.size.width, height: PermissionCard.size.height)
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }
}

/// The app's icon, dragged like the app itself out of Finder. SwiftUI's own
/// `onDrag` hands over a promise instead, which System Settings refuses.
struct AppDragTile: NSViewRepresentable {
    let app: URL

    func makeNSView(context _: Context) -> Tile { Tile(app: app) }
    func updateNSView(_ view: Tile, context _: Context) { view.app = app }

    final class Tile: NSView, NSDraggingSource {
        var app: URL { didSet { needsDisplay = true } }

        init(app: URL) {
            self.app = app
            super.init(frame: NSRect(x: 0, y: 0, width: 60, height: 60))
            setAccessibilityElement(true)
            setAccessibilityRole(.image)
            setAccessibilityLabel(app.deletingPathExtension().lastPathComponent)
        }

        @available(*, unavailable)
        required init?(coder _: NSCoder) { nil }

        private var icon: NSImage { NSWorkspace.shared.icon(forFile: app.path) }

        override func draw(_: NSRect) { icon.draw(in: bounds) }
        override func acceptsFirstMouse(for _: NSEvent?) -> Bool { true }
        override func resetCursorRects() { addCursorRect(bounds, cursor: .openHand) }
        override func mouseDown(with _: NSEvent) {}

        override func mouseDragged(with event: NSEvent) {
            let item = NSDraggingItem(pasteboardWriter: app as NSURL)
            item.setDraggingFrame(bounds, contents: icon)
            beginDraggingSession(with: [item], event: event, source: self)
        }

        func draggingSession(_: NSDraggingSession, sourceOperationMaskFor _: NSDraggingContext) -> NSDragOperation { [.copy, .link, .generic] }
    }
}
