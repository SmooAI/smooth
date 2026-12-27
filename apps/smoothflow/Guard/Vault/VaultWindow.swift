import AppKit
import CoreImage.CIFilterBuiltins
import SwiftUI

/// The vault for the person: make it, add and change logins, see who used what. It lives
/// here and not in SmoothFlow because agents run inside SmoothFlow's reach. No program can
/// take a picture of it.
@MainActor
final class VaultWindow: NSObject, NSWindowDelegate {
    private let keeper: VaultKeeper
    private var window: NSWindow?

    init(keeper: VaultKeeper) { self.keeper = keeper }

    func show() {
        keeper.refresh()
        if window == nil {
            let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 620, height: 560), styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
            w.title = "Vault"
            w.contentMinSize = NSSize(width: 520, height: 420)
            w.isReleasedWhenClosed = false
            w.sharingType = .none
            w.backgroundColor = Theme.ground
            w.delegate = self
            w.contentView = NSHostingView(rootView: VaultView(keeper: keeper))
            w.center()
            window = w
        }
        NSApp.activate()
        window?.orderFrontRegardless()
        window?.makeKey()
    }

    /// What was typed is gone with it.
    func windowWillClose(_: Notification) {
        window?.contentView = nil
        window = nil
        keeper.connecting = nil
        keeper.hideCode()
    }

    /// Without a menu, ⌘V does nothing in a field.
    static func menu() -> NSMenu {
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        let window = NSMenu(title: "Window")
        window.addItem(withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        let bar = NSMenu()
        for m in [NSMenu(title: "SmoothFlow Guard"), edit, window] {
            let item = NSMenuItem()
            item.submenu = m
            bar.addItem(item)
        }
        return bar
    }
}

/// A sheet is a window of its own, which other programs could take a picture of.
private struct Unseen: NSViewRepresentable {
    final class Look: NSView {
        override func viewWillMove(toWindow w: NSWindow?) {
            w?.sharingType = .none
            super.viewWillMove(toWindow: w)
        }
    }
    func makeNSView(context _: Context) -> Look { Look() }
    func updateNSView(_: Look, context _: Context) {}
}

extension View {
    func unseenByOthers() -> some View { background(Unseen()) }
}

struct VaultView: View {
    @ObservedObject var keeper: VaultKeeper
    /// Shown once, right after the vault was made.
    @State private var newCode: String?
    @State private var editing: VaultLogin?
    @State private var removing: VaultSummary?
    @State private var problem: String?
    @State private var isBusy = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.xl) {
                if let newCode {
                    RecoveryCodeView(code: newCode) { self.newCode = nil }
                } else {
                    switch keeper.state {
                    case .none: welcome
                    case .locked: RecoverView { code in work { try keeper.recover(code: code) } }
                    case .ready: ready
                    }
                }
                if let problem {
                    Text(problem).font(Theme.TextStyle.callout).foregroundStyle(Color(Theme.danger)).accessibilityIdentifier("vault.problem")
                }
            }
            .padding(Theme.Space.xl)
            .frame(maxWidth: .infinity, alignment: .topLeading)
        }
        .background(Color(Theme.ground))
        .disabled(isBusy)
        .sheet(item: $editing) { l in
            VaultLoginForm(login: l) { changed in try keeper.save(changed) }.unseenByOthers()
        }
        .sheet(isPresented: Binding(get: { keeper.connecting != nil && keeper.state == .ready }, set: { if !$0 { keeper.connecting = nil } })) {
            ConnectBrowserView(keeper: keeper).unseenByOthers()
        }
        .sheet(isPresented: Binding(get: { keeper.joining != nil && keeper.state == .ready }, set: { if !$0 { keeper.hideCode() } })) {
            ConnectPhoneView(keeper: keeper).unseenByOthers()
        }
        .confirmationDialog("Delete \(removing?.title ?? "")?", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), presenting: removing) { s in
            Button("Delete", role: .destructive) { work { try keeper.remove(s) } }
        } message: { _ in
            Text("The password can't be brought back.")
        }
    }

    /// Touch ID holds up whoever asks for it.
    private func work(_ body: @escaping @Sendable () throws -> Void) {
        isBusy = true
        problem = nil
        Task.detached {
            let why: String?
            do { try body(); why = nil } catch { why = error.localizedDescription }
            await MainActor.run { isBusy = false; problem = why }
        }
    }

    // MARK: pages

    private var welcome: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text("Let agents sign in without seeing your passwords").font(Theme.TextStyle.pageTitle).foregroundStyle(Color(Theme.ink))
            Text("When an agent reaches a sign-in page, you say yes with Touch ID and the vault fills it in. The agent is only told that it was filled.")
            Text("The vault stays on this Mac, locked by its security chip. Keep your own password manager: this is for the logins your agents need.")
            Button("Make the vault") {
                isBusy = true
                problem = nil
                Task.detached {
                    let made = Result { try keeper.create() }
                    await MainActor.run {
                        isBusy = false
                        switch made {
                        case let .success(code): newCode = code
                        case let .failure(e): problem = e.localizedDescription
                        }
                    }
                }
            }
            .buttonStyle(PresencePrimaryButtonStyle()).controlSize(.large)
            .accessibilityIdentifier("vault.create")
        }
        .font(Theme.TextStyle.body)
        .foregroundStyle(Color(Theme.muted))
    }

    @ViewBuilder private var ready: some View {
        HStack(alignment: .firstTextBaseline) {
            Text("Vault").font(Theme.TextStyle.pageTitle).foregroundStyle(Color(Theme.ink))
            Spacer()
            Button("Add a login") { editing = .new() }.buttonStyle(PresencePrimaryButtonStyle())
                .accessibilityIdentifier("vault.add")
        }
        if keeper.logins.isEmpty {
            Text("No logins yet. Add one for a site your agents should sign in to.").font(Theme.TextStyle.body).foregroundStyle(Color(Theme.muted))
        } else {
            VStack(spacing: 0) {
                ForEach(keeper.logins) { l in
                    if l != keeper.logins.first { PresenceDivider() }
                    row(l)
                }
            }
            .background(Color(Theme.surface), in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Color(Theme.border)))
        }
        if !keeper.browsers.isEmpty {
            section("Browsers that can be filled in") {
                ForEach(keeper.browsers) { b in
                    line("\(b.name), since \(b.since.formatted(date: .abbreviated, time: .omitted))", nil) {
                        Button("Disconnect") { work { try keeper.disconnect(b) } }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
                    }
                }
            }
        }
        section("Approve from your phone") {
            ForEach(keeper.phones) { p in
                line("\(p.name), since \(p.since.formatted(date: .abbreviated, time: .omitted))", nil) {
                    Button("Disconnect") { work { try keeper.disconnect(p) } }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
                }
            }
            if keeper.phones.isEmpty {
                Text("When you are away from the Mac, say yes with Face ID in SmoothFlow on your iPhone.").font(Theme.TextStyle.body).foregroundStyle(Color(Theme.muted))
            }
            Button("Connect a phone") { work { try keeper.showCode() } }.buttonStyle(PresenceSecondaryButtonStyle())
                .accessibilityIdentifier("vault.phone.add")
        }
        if !keeper.uses.isEmpty {
            section("Last used") {
                ForEach(keeper.uses.prefix(30)) { u in
                    line("\(u.agent) signed in to \(VaultOrigin.shown(u.origin))", "\(u.title): \(u.what.joined(separator: ", "))\(u.by.map { ". Approved on \($0)" } ?? "")") {
                        Text(u.at.formatted(date: .abbreviated, time: .shortened)).font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.muted))
                    }
                }
            }
        }
    }

    private func row(_ l: VaultSummary) -> some View {
        line(l.title, [l.username, l.origins.map(VaultOrigin.shown).joined(separator: ", "), l.hasCode ? "with codes" : ""].filter { !$0.isEmpty }.joined(separator: "  ·  ")) {
            Button("Edit") {
                isBusy = true
                problem = nil
                Task.detached {
                    let got = Result { try keeper.read(l.id, title: l.title) }
                    await MainActor.run {
                        isBusy = false
                        switch got {
                        case let .success(login): editing = login
                        case let .failure(e): problem = e.localizedDescription
                        }
                    }
                }
            }
            .buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
            Button("Delete") { removing = l }.buttonStyle(PresenceDestructiveButtonStyle()).controlSize(.small)
        }
        .padding(.horizontal, Theme.Space.md)
        .padding(.vertical, Theme.Space.sm)
    }

    private func section(_ title: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            Text(title).font(Theme.TextStyle.sectionTitle).foregroundStyle(Color(Theme.ink))
            content()
        }
    }

    private func line(_ title: String, _ detail: String?, @ViewBuilder _ end: () -> some View) -> some View {
        HStack(spacing: Theme.Space.sm) {
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(Theme.TextStyle.body).foregroundStyle(Color(Theme.ink))
                if let detail { Text(detail).font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.muted)) }
            }
            .lineLimit(2)
            Spacer()
            end()
        }
    }
}

private struct RecoveryCodeView: View {
    let code: String
    let done: () -> Void
    @State private var last = ""

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text("Write down the recovery code").font(Theme.TextStyle.pageTitle).foregroundStyle(Color(Theme.ink))
            Text("It opens the vault if this Mac is lost or your fingerprints change. It is shown only now, and nobody can give it to you again. Keep it on paper or in your password manager.")
            Text(code)
                .font(.system(size: 17, weight: .medium, design: .monospaced))
                .foregroundStyle(Color(Theme.ink))
                .textSelection(.enabled)
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity)
                .background(Color(Theme.surface), in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
                .accessibilityIdentifier("vault.code")
            HStack {
                TextField("Type its last 4 characters", text: $last).textFieldStyle(.roundedBorder).frame(width: 220).onSubmit { if isRight { done() } }
                Button("I have it", action: done).buttonStyle(PresencePrimaryButtonStyle()).disabled(!isRight)
            }
        }
        .font(Theme.TextStyle.body)
        .foregroundStyle(Color(Theme.muted))
    }

    private var isRight: Bool { VaultCrypto.normalised(last, length: 4) == String(code.suffix(4)) }
}

private struct RecoverView: View {
    let open: (String) -> Void
    @State private var code = ""

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text("Open the vault on this Mac").font(Theme.TextStyle.pageTitle).foregroundStyle(Color(Theme.ink))
            Text("There is a vault here, but this Mac's security chip has no key for it. Type its recovery code once; after that, Touch ID opens it.")
            HStack {
                SecureField("Recovery code", text: $code).textFieldStyle(.roundedBorder).onSubmit { open(code) }
                Button("Open") { open(code) }.buttonStyle(PresencePrimaryButtonStyle()).disabled(code.isEmpty)
            }
        }
        .font(Theme.TextStyle.body)
        .foregroundStyle(Color(Theme.muted))
    }
}

private struct ConnectBrowserView: View {
    let keeper: VaultKeeper
    @State private var code = ""
    @State private var problem: String?
    @State private var isBusy = false

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text("Connect this browser").font(Theme.TextStyle.sectionTitle).foregroundStyle(Color(Theme.ink))
            Text("Click the Smooth icon in your browser's toolbar and type the vault code it shows. Take it from nowhere else, and not from an agent.")
                .fixedSize(horizontal: false, vertical: true)
            TextField("Vault code", text: $code).textFieldStyle(.roundedBorder).font(.system(size: 15, design: .monospaced)).onSubmit(connect)
                .accessibilityIdentifier("vault.pair.code")
            if let problem { Text(problem).foregroundStyle(Color(Theme.danger)).fixedSize(horizontal: false, vertical: true) }
            HStack {
                Spacer()
                Button("Cancel") { keeper.connecting = nil }.buttonStyle(PresenceSecondaryButtonStyle())
                Button("Connect", action: connect).buttonStyle(PresencePrimaryButtonStyle()).disabled(code.isEmpty || isBusy)
            }
        }
        .font(Theme.TextStyle.body)
        .foregroundStyle(Color(Theme.muted))
        .padding(Theme.Space.xl)
        .frame(width: 420)
        .background(Color(Theme.ground))
    }

    private func connect() {
        guard let key = keeper.connecting, !isBusy else { return }
        isBusy = true
        problem = nil
        let typed = code
        Task.detached {
            let why: String?
            do { try keeper.connect(key, code: typed, name: "Chrome"); why = nil } catch { why = error.localizedDescription }
            await MainActor.run { isBusy = false; problem = why }
        }
    }
}

private struct ConnectPhoneView: View {
    @ObservedObject var keeper: VaultKeeper
    @State private var problem: String?
    @State private var isBusy = false

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text("Connect a phone").font(Theme.TextStyle.sectionTitle).foregroundStyle(Color(Theme.ink))
            switch keeper.joining {
            case let .shown(link):
                Text("Scan this with your iPhone's camera. It opens SmoothFlow, which has to be paired with this Mac already.")
                    .fixedSize(horizontal: false, vertical: true)
                if let code = Self.picture(of: link.url) {
                    // Black on white in dark mode too: some cameras need it.
                    Image(nsImage: code).interpolation(.none).resizable().frame(width: 240, height: 240)
                        .padding(Theme.Space.md)
                        .background(.white, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
                        .frame(maxWidth: .infinity)
                        .accessibilityLabel("Code for your phone")
                }
                Text("Good for one phone, for five minutes.").font(Theme.TextStyle.caption)
            case let .answered(h, link):
                Text("\(h.name) scanned the code. With Face ID it will then be able to approve every sign-in, like your finger here.")
                    .fixedSize(horizontal: false, vertical: true)
                Button(isBusy ? "Touch the sensor…" : "Allow with Touch ID") {
                    isBusy = true
                    problem = nil
                    Task.detached {
                        let why: String?
                        do { try keeper.join(h, link); why = nil } catch { why = error.localizedDescription }
                        await MainActor.run { isBusy = false; problem = why }
                    }
                }
                .buttonStyle(PresencePrimaryButtonStyle()).disabled(isBusy)
                .accessibilityIdentifier("vault.phone.allow")
            case let .done(name):
                Text("\(name) can approve sign-ins now.")
            case nil:
                EmptyView()
            }
            if let problem { Text(problem).foregroundStyle(Color(Theme.danger)).fixedSize(horizontal: false, vertical: true) }
            HStack {
                Spacer()
                if case .done = keeper.joining {
                    Button("Done") { keeper.hideCode() }.buttonStyle(PresencePrimaryButtonStyle())
                } else {
                    Button("Cancel") { keeper.hideCode() }.buttonStyle(PresenceSecondaryButtonStyle())
                }
            }
        }
        .font(Theme.TextStyle.body)
        .foregroundStyle(Color(Theme.muted))
        .padding(Theme.Space.xl)
        .frame(width: 420)
        .background(Color(Theme.ground))
    }

    static func picture(of text: String) -> NSImage? {
        let f = CIFilter.qrCodeGenerator()
        f.message = Data(text.utf8)
        f.correctionLevel = "M"
        guard let out = f.outputImage, let cg = CIContext().createCGImage(out, from: out.extent) else { return nil }
        return NSImage(cgImage: cg, size: out.extent.size)
    }
}

private struct VaultLoginForm: View {
    @State var login: VaultLogin
    let save: @Sendable (VaultLogin) throws -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var sites = ""
    @State private var seed = ""
    @State private var isShown = false
    @State private var isBusy = false
    @State private var problem: String?
    @State private var isNew = false

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text(isNew ? "Add a login" : "Change \(login.title)").font(Theme.TextStyle.sectionTitle).foregroundStyle(Color(Theme.ink))
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: Theme.Space.md, verticalSpacing: Theme.Space.sm) {
                field("Name") { TextField("GitHub", text: $login.title) }
                field("Site") { TextField("github.com", text: $sites) }
                hint("The address where you type the password. More than one: put a space between them.")
                field("Username") { TextField("you@example.com", text: $login.username) }
                field("Password") {
                    HStack {
                        if isShown { TextField("", text: $login.password) } else { SecureField("", text: $login.password) }
                        Button(isShown ? "Hide" : "Show") { isShown.toggle() }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
                    }
                }
                field("Code setup key") { SecureField(login.totp == nil ? "optional" : "kept; type a new one to change it", text: $seed) }
                hint("For sites that ask for a 6-digit code: the setup key the site shows next to its QR code.")
            }
            .textFieldStyle(.roundedBorder)
            .autocorrectionDisabled()
            if let problem { Text(problem).foregroundStyle(Color(Theme.danger)).fixedSize(horizontal: false, vertical: true) }
            HStack {
                if login.totp != nil { Button("Remove codes") { login.totp = nil }.buttonStyle(PresenceDestructiveButtonStyle()) }
                Spacer()
                Button("Cancel") { dismiss() }.buttonStyle(PresenceSecondaryButtonStyle()).keyboardShortcut(.cancelAction)
                Button("Save with Touch ID", action: store).buttonStyle(PresencePrimaryButtonStyle()).disabled(isBusy).keyboardShortcut(.defaultAction)
            }
        }
        .font(Theme.TextStyle.body)
        .foregroundStyle(Color(Theme.muted))
        .padding(Theme.Space.xl)
        .frame(width: 500)
        .background(Color(Theme.ground))
        .onAppear {
            isNew = login.password.isEmpty
            sites = login.origins.map(VaultOrigin.shown).joined(separator: " ")
        }
    }

    private func field(_ name: String, @ViewBuilder _ content: () -> some View) -> some View {
        GridRow { Text(name); content().accessibilityLabel(name) }
    }

    private func hint(_ text: String) -> some View {
        GridRow { Color.clear.frame(width: 1, height: 1); Text(text).font(Theme.TextStyle.caption).fixedSize(horizontal: false, vertical: true) }
    }

    private func store() {
        var l = login
        do {
            l.origins = try sites.split(whereSeparator: { $0.isWhitespace || $0 == "," }).map { try VaultOrigin.parse(String($0)) }
            if !seed.isEmpty { l.totp = try VaultTotp.parse(seed) }
        } catch { problem = error.localizedDescription; return }
        isBusy = true
        problem = nil
        let changed = l, save = save
        Task.detached {
            let why: String?
            do { try save(changed); why = nil } catch { why = error.localizedDescription }
            await MainActor.run {
                isBusy = false
                problem = why
                if why == nil { dismiss() }
            }
        }
    }
}
