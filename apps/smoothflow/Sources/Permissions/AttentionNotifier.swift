import Foundation
import UserNotifications

/// Which attention reasons post a notification. Every attention behavior is a
/// setting (Settings ▸ Attention); defaults are all on.
struct NotifySettings: Equatable {
    var permission = true
    var question = true
    var usageLimit = true
    var crashed = true
    var held = true
    var finished = true
    var sound = true

    static let keys: [(String, WritableKeyPath<NotifySettings, Bool>)] = [
        ("notify.permission", \.permission), ("notify.question", \.question), ("notify.usageLimit", \.usageLimit),
        ("notify.crashed", \.crashed), ("notify.held", \.held), ("notify.finished", \.finished), ("notify.sound", \.sound),
    ]

    static func load(_ d: UserDefaults = .standard) -> NotifySettings {
        var s = NotifySettings()
        for (k, kp) in keys where d.object(forKey: k) != nil { s[keyPath: kp] = d.bool(forKey: k) }
        return s
    }

    func save(_ d: UserDefaults = .standard) {
        for (k, kp) in Self.keys { d.set(self[keyPath: kp], forKey: k) }
    }
}

/// A notification the shell wants to post — plain data so the mapping is testable.
struct AttentionNotification: Equatable {
    var sessionId: String
    var title: String
    var body: String
    var category: String
}

enum AttentionNotifier {
    static let categoryPermission = "smoothflow.permission"
    static let categoryGeneric = "smoothflow.attention"
    static let categoryQuestion = "smoothflow.question"
    static let sessionKey = "sessionId"
    /// On a notification from the board: where it leads, as JSON of a `BoardPlace`.
    static let placeKey = "place"
    static let agentKey = "agent"
    static let requestKey = "requestId"

    /// attention → notification (nil = setting off, or nothing to say).
    static func notification(for session: Session, settings: NotifySettings) -> AttentionNotification? {
        let name = session.tabTitle
        if session.state == .done || session.state == .dead {
            guard settings.finished else { return nil }
            let how = session.state == .done ? "finished" : "died (exit \(session.exitCode.map(String.init) ?? "?"))"
            return AttentionNotification(sessionId: session.id, title: "\(name) \(how)", body: [session.projectName, session.pearlId ?? ""].filter { !$0.isEmpty }.joined(separator: " · "), category: categoryGeneric)
        }
        guard let a = session.attention else { return nil }
        switch a.reason {
        case .permission:
            guard settings.permission else { return nil }
            return AttentionNotification(sessionId: session.id, title: "\(name) needs approval", body: a.detail ?? "Permission request", category: categoryPermission)
        case .question:
            guard settings.question else { return nil }
            return AttentionNotification(sessionId: session.id, title: "\(name) has a question", body: a.detail ?? "", category: categoryGeneric)
        case .usageLimit:
            guard settings.usageLimit else { return nil }
            let when = a.resumeDate.map { " · resumes \(Self.timeFormatter.string(from: $0))" } ?? ""
            return AttentionNotification(sessionId: session.id, title: "\(name) hit the usage limit", body: "Resumes on its own\(when)", category: categoryGeneric)
        case .crashed:
            guard settings.crashed else { return nil }
            return AttentionNotification(sessionId: session.id, title: "\(name) crashed", body: a.detail ?? "Relaunch gave up after 3 tries", category: categoryGeneric)
        case .held:
            guard settings.held else { return nil }
            return AttentionNotification(sessionId: session.id, title: "\(name) is held by another process", body: a.detail ?? "pid \(a.pid.map(String.init) ?? "?")", category: categoryGeneric)
        case .restorable:
            guard settings.crashed else { return nil }
            return AttentionNotification(sessionId: session.id, title: "\(name) is waiting to be resumed", body: a.detail ?? "", category: categoryGeneric)
        case .unknown:
            return nil
        }
    }

    static let timeFormatter: DateFormatter = {
        let f = DateFormatter(); f.dateStyle = .none; f.timeStyle = .short; return f
    }()

    static func registerCategories() {
        let allow = UNNotificationAction(identifier: "allow", title: "Allow", options: [])
        let deny = UNNotificationAction(identifier: "deny", title: "Deny", options: [.destructive])
        let permission = UNNotificationCategory(identifier: categoryPermission, actions: [allow, deny], intentIdentifiers: [])
        let answer = UNTextInputNotificationAction(identifier: "answer", title: "Answer", options: [], textInputButtonTitle: "Send", textInputPlaceholder: "Your answer")
        let question = UNNotificationCategory(identifier: categoryQuestion, actions: [answer], intentIdentifiers: [])
        let generic = UNNotificationCategory(identifier: categoryGeneric, actions: [], intentIdentifiers: [])
        UNUserNotificationCenter.current().setNotificationCategories([permission, question, generic])
    }

    static func post(_ n: AttentionNotification, requestId: String?, sound: Bool) {
        let content = UNMutableNotificationContent()
        content.title = n.title
        content.body = n.body
        content.categoryIdentifier = n.category
        content.userInfo = [sessionKey: n.sessionId, requestKey: requestId ?? ""]
        if sound { content.sound = .default }
        // One live notification per session: a newer attention replaces the old.
        let req = UNNotificationRequest(identifier: "session:\(n.sessionId)", content: content, trigger: nil)
        UNUserNotificationCenter.current().add(req)
    }

    static func clear(sessionId: String) {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["session:\(sessionId)"])
    }
}

/// What changed on the board that a person should hear about when they are not
/// looking: an agent that now waits for them, a project that got finished.
struct BoardNotification: Equatable {
    var id: String
    var title: String
    var body: String
    var category = AttentionNotifier.categoryGeneric
    var place: BoardPlace
    /// Who asks, so the answer can go straight back.
    var agent: String?

    static func id(asks agent: String) -> String { "agent:\(agent)" }

    /// `sessionsWait`: a session already said it needs the person. An agent
    /// without a terminal here may be that very session, so it isn't told twice.
    static func news(from old: Board, to new: Board, settings: NotifySettings, sessionsWait: Bool) -> [BoardNotification] {
        let before = Dictionary(old.agents.map { ($0.name, $0) }, uniquingKeysWith: { a, _ in a })
        let asks: [BoardNotification] = new.asks.compactMap { job in
            let who = job.who
            guard who.isLive else { return nil }
            if let was = before[who.name], was.needsYou, was.question == who.question { return nil }
            guard who.question != nil ? settings.question : settings.permission else { return nil }
            if !who.hasTerminal, who.question == nil, sessionsWait { return nil }
            let work = (job.project ?? job.card).map { WorkName.of($0.title) }
            return BoardNotification(id: id(asks: who.name),
                                     title: "\(who.name) \(who.question == nil ? "needs your permission" : "asks")" + (work.map { " · \($0)" } ?? ""),
                                     body: who.question ?? (who.hasTerminal ? "Its terminal shows what for." : "Look in the window it runs in."),
                                     category: who.question == nil ? AttentionNotifier.categoryGeneric : AttentionNotifier.categoryQuestion,
                                     place: .agent(who.name), agent: who.name)
        }
        guard settings.finished else { return asks }
        let open = Set(old.projects.filter { !$0.card.isDone }.map(\.place))
        return asks + new.projects.filter { $0.card.isDone && open.contains($0.place) }.map {
            BoardNotification(id: "project:\($0.root):\($0.card.id)", title: "\($0.title) is finished", body: $0.card.tasksDone, place: $0.place)
        }
    }

    /// Agents that waited and no longer do: what was said about them is stale.
    static func settled(from old: Board, to new: Board) -> [String] {
        let waiting = Set(new.agents.filter { $0.needsYou && $0.isLive }.map(\.name))
        return old.agents.filter { $0.needsYou && !waiting.contains($0.name) }.map { id(asks: $0.name) }
    }

    func post(sound: Bool) {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.categoryIdentifier = category
        content.userInfo = [AttentionNotifier.agentKey: agent ?? "", AttentionNotifier.placeKey: (try? JSONEncoder().encode(place)) ?? Data()]
        if sound { content.sound = .default }
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
    }
}
