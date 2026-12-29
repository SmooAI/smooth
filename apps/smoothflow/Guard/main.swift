import AppKit

/// SmoothFlow Guard: the only part of SmoothFlow that may use other apps, and the one
/// that holds the vault.
///
/// macOS lets everything an app starts use the app's permissions, and SmoothFlow starts
/// the agents. If SmoothFlow held Accessibility, any agent could click and type anywhere
/// without the question. So this separate app holds it. It starts nothing, loads nobody
/// else's code, and takes no setting from a file or its surroundings that an agent could change.
final class GuardDelegate: NSObject, NSApplicationDelegate {
    private let vault = VaultKeeper()
    private lazy var computer = ComputerUse(vault: vault, screen: screen)
    private let screen = ScreenShare { try ScreenCapture.make() }
    private var window: VaultWindow?
    private var panel: ComputerPanel?
    private var ending: DispatchSourceProcess?

    func applicationDidFinishLaunching(_: Notification) {
        guard let owner = Self.owner(of: Bundle.main.bundleURL, among: NSWorkspace.shared.runningApplications) else { return NSApp.terminate(nil) }
        let source = DispatchSource.makeProcessSource(identifier: owner.processIdentifier, eventMask: .exit, queue: .main)
        source.setEventHandler { NSApp.terminate(nil) }
        source.resume()
        ending = source
        // It may have quit just before.
        if owner.isTerminated { return NSApp.terminate(nil) }
        NSApp.mainMenu = VaultWindow.menu()
        let window = VaultWindow(keeper: vault)
        self.window = window
        vault.openWindow = { window.show() }
        // Nobody is at the Mac: an agent asks again.
        DistributedNotificationCenter.default().addObserver(forName: .init("com.apple.screenIsLocked"), object: nil, queue: .main) { [vault, screen, computer] _ in
            vault.lockUp()
            screen.stop("Your Mac was locked.")
            MainActor.assumeIsolated { computer.leftAlone() }
        }
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.willSleepNotification, object: nil, queue: .main) { [vault] _ in vault.lockUp() }
        panel = ComputerPanel(use: computer, vault: vault, screen: screen)
        computer.start()
        screen.start()
    }

    func applicationWillTerminate(_: Notification) {
        computer.end()
        screen.end()
    }

    /// The SmoothFlow this one is a copy from: they come and go together. A copy left from
    /// an older SmoothFlow has none. The signature is in the program, so it is compared too.
    static func owner(of bundle: URL, among apps: [NSRunningApplication]) -> NSRunningApplication? {
        apps.first { app in app.bundleURL.map { ships(bundle, in: $0) } ?? false }
    }

    static func ships(_ bundle: URL, in app: URL) -> Bool {
        let name = "Contents/MacOS/SmoothFlow Guard"
        let shipped = app.appendingPathComponent("Contents/Helpers/SmoothFlow Guard.app").appendingPathComponent(name)
        return FileManager.default.fileExists(atPath: shipped.path)
            && FileManager.default.contentsEqual(atPath: shipped.path, andPath: bundle.appendingPathComponent(name).path)
    }
}

let app = NSApplication.shared
let delegate = GuardDelegate()
// The unit tests run inside this app.
if ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] == nil { app.delegate = delegate }
app.setActivationPolicy(.accessory)
app.run()
