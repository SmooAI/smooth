/// What the sessions list says when it has no rows. A filter that hides every row
/// is not "No sessions · Start one below." (there are sessions, just not in that
/// bucket), and a Mac that doesn't answer is not a phone without a Mac.
struct EmptyBoard: Equatable {
    let title: String
    let hint: String
    var showAll = false

    static func of(connection: FlowStore.Connection, filter: FlowBucket?, hasSessions: Bool, useMock: Bool, tailnet: Bool = false) -> EmptyBoard {
        if let filter, hasSessions {
            return EmptyBoard(title: "Nothing in \(filter.label)", hint: "Other sessions are hidden by the filter.", showAll: true)
        }
        switch connection {
        case .connected: return EmptyBoard(title: "No sessions", hint: "Start one below.")
        case .connecting: return EmptyBoard(title: "Connecting…", hint: useMock ? "Dialing the mock server." : "Reaching your Mac.")
        case .offline: return useMock
            ? EmptyBoard(title: "Not connected", hint: "Is the mock server running?")
            : tailnet
            ? EmptyBoard(title: "Your Mac doesn't answer", hint: "Is it awake, and is Tailscale on, there and on this phone?")
            : EmptyBoard(title: "Not connected", hint: "Pair this phone with your Mac to begin.")
        }
    }
}
