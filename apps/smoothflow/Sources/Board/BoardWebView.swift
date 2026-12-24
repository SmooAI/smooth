import AppKit
import WebKit

/// Smooth's own web page inside the app: messages, tasks, documents and
/// changes, next to the native terminals. Only the daemon's page loads here, so
/// unlike a browser pane it gets the daemon's token.
@MainActor
final class BoardWebView: NSView, WKNavigationDelegate, WKUIDelegate {
    /// `page` fills the window; `beside` is a column next to a terminal
    /// (`frameFrom` in `flow.ts`).
    enum Frame: String { case page, beside }

    /// The person followed a link to a project or an agent.
    var onOpen: ((BoardPlace) -> Void)?
    /// The person went to the overview or to a new project.
    var onPage: ((CenterViewController.Page) -> Void)?

    private let shape: Frame
    private let web: BrowserWebView
    private let message = NSTextField(wrappingLabelWithString: "")
    private var address: DaemonAddress.Endpoint?
    /// The place on screen, as the page's address has it.
    private var here = ""
    private var observation: NSKeyValueObservation?

    init(_ shape: Frame) {
        self.shape = shape
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        web = BrowserWebView(frame: .zero, configuration: config)
        super.init(frame: .zero)
        web.navigationDelegate = self
        web.uiDelegate = self
        web.underPageBackgroundColor = Self.ground
        message.alignment = .center
        message.textColor = Theme.muted
        message.isHidden = true
        setAccessibilityIdentifier("board.\(shape.rawValue)")
        for v in [web, message] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
        }
        NSLayoutConstraint.activate([
            web.leadingAnchor.constraint(equalTo: leadingAnchor), web.trailingAnchor.constraint(equalTo: trailingAnchor),
            web.topAnchor.constraint(equalTo: topAnchor), web.bottomAnchor.constraint(equalTo: bottomAnchor),
            message.centerYAnchor.constraint(equalTo: centerYAnchor),
            message.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 20), message.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -20),
        ])
        observation = web.observe(\.url) { [weak self] _, _ in
            DispatchQueue.main.async { self?.moved() }
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    /// The page's own ground, so nothing flashes white before it is drawn.
    private static let ground = NSColor(srgbRed: 0x14 / 255, green: 0x11 / 255, blue: 0x10 / 255, alpha: 1)

    /// Show the place `hash` names. A page that is there already only changes
    /// its address, so a half-written message is not lost to a reload.
    func show(hash next: String, at endpoint: DaemonAddress.Endpoint?) {
        guard let endpoint else { return }
        let isLoaded = address == endpoint && web.url != nil && message.isHidden
        guard !isLoaded || next != here else { return }
        here = next
        if isLoaded {
            guard let quoted = try? JSONEncoder().encode("#" + next), let js = String(data: quoted, encoding: .utf8) else { return }
            web.evaluateJavaScript("location.hash = \(js)")
        } else {
            address = endpoint
            load(endpoint)
        }
    }

    private func load(_ endpoint: DaemonAddress.Endpoint) {
        let scripts = web.configuration.userContentController
        scripts.removeAllUserScripts()
        if let token = endpoint.token, let quoted = try? JSONEncoder().encode(token), let js = String(data: quoted, encoding: .utf8) {
            scripts.addUserScript(WKUserScript(source: "window.__SMOOTH_TOKEN__ = \(js);", injectionTime: .atDocumentStart, forMainFrameOnly: true))
        }
        message.isHidden = true
        web.isHidden = false
        web.load(URLRequest(url: Self.url(endpoint, shape: shape, hash: here)))
    }

    nonisolated static func url(_ endpoint: DaemonAddress.Endpoint, shape: Frame, hash: String) -> URL {
        var c = URLComponents(url: endpoint.httpBase.appendingPathComponent("flow"), resolvingAgainstBaseURL: false)!
        c.queryItems = [URLQueryItem(name: "in", value: shape.rawValue)]
        c.percentEncodedFragment = hash.isEmpty ? nil : hash
        return c.url!
    }

    func focusContent() {
        web.keyboardGranted = true
        window?.makeFirstResponder(web)
        web.keyboardGranted = false
    }

    /// The page went somewhere by itself: a link, or a project just made.
    private func moved() {
        guard let now = web.url, Self.isOurs(now, address) else { return }
        let next = now.fragment(percentEncoded: true) ?? ""
        guard next != here else { return }
        let was = BoardPlace(hash: here)
        here = next
        guard let place = BoardPlace(hash: next) else { onPage?(next == "new" ? .new : .home); return }
        if place != was { onOpen?(place) }
    }

    nonisolated static func isOurs(_ url: URL, _ endpoint: DaemonAddress.Endpoint?) -> Bool {
        guard let base = endpoint?.httpBase else { return false }
        return url.scheme == base.scheme && url.host == base.host && url.port == base.port && url.path == "/flow"
    }

    // MARK: WKNavigationDelegate, WKUIDelegate

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard let url = action.request.url else { return decisionHandler(.cancel) }
        // Nothing but our own page may run with the token.
        if action.targetFrame?.isMainFrame == true, Self.isOurs(url, address) { return decisionHandler(.allow) }
        decisionHandler(.cancel)
        if action.navigationType == .linkActivated { Self.openOutside(url) }
    }

    func webView(_ webView: WKWebView, createWebViewWith _: WKWebViewConfiguration, for action: WKNavigationAction, windowFeatures _: WKWindowFeatures) -> WKWebView? {
        if action.navigationType == .linkActivated, let url = action.request.url { Self.openOutside(url) }
        return nil
    }

    /// A link an agent wrote opens in the person's browser, if it is a web page.
    private static func openOutside(_ url: URL) {
        if BrowserURL.isWeb(url) { NSWorkspace.shared.open(url) }
    }

    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse, decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void) {
        let status = (response.response as? HTTPURLResponse)?.statusCode ?? 200
        guard status < 400 else {
            decisionHandler(.cancel)
            return failed("This daemon is too old to show projects. Update it.")
        }
        decisionHandler(.allow)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation _: WKNavigation!, withError error: Error) {
        let e = error as NSError
        // Cancelled by us, or by the next load.
        guard e.code != NSURLErrorCancelled, !(e.domain == "WebKitErrorDomain" && e.code == 102) else { return }
        failed("Can't reach the daemon.")
    }

    func webViewWebContentProcessDidTerminate(_: WKWebView) {
        if let address { load(address) }
    }

    private func failed(_ said: String) {
        message.stringValue = said
        message.isHidden = false
        web.isHidden = true
    }
}
