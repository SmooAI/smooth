import Foundation
import Observation

/// What a person and an agent said to each other, and what it did in between. The Mac
/// reads it from the agent's own log, a page at a time, whichever program runs it
/// (`th board talk`).
struct Conversation: Decodable, Equatable, Sendable {
    enum By: String, Decodable, Sendable { case you, agent, work, note }

    struct Step: Decodable, Equatable, Identifiable, Sendable {
        var id, title: String
        var isRunning, isFailed: Bool
    }

    struct Item: Decodable, Equatable, Identifiable, Sendable {
        /// The same thing has the same id in every page.
        var id: String
        var by: By
        /// Markdown when the agent says it. For work: all of it in a few words.
        var text: String
        var steps: [Step]?
    }

    /// The person's words, and the names of the files that went along from a phone.
    static func parts(of text: String) -> (words: String, files: [String]) {
        var lines = text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        var files: [String] = []
        while let last = lines.last, last.hasPrefix("/"), last.contains("/.smooth/phone-files/") {
            files.insert(String(last.split(separator: "/").last ?? ""), at: 0)
            lines.removeLast()
        }
        return (lines.joined(separator: "\n"), files)
    }

    /// What its terminal asks now.
    struct Question: Decodable, Equatable, Sendable {
        struct Option: Equatable { var name, more: String }
        var id, text: String
        /// None: this one can only be answered in its terminal.
        var options: [String]
        var takesWords: Bool

        /// With its place in the list. The one to write something else in is the composer.
        var choices: [(place: Int, option: Option)] {
            options.enumerated().filter { !takesWords || $0.element != "Type something" }.map { n, words in
                let lines = words.split(separator: "\n", maxSplits: 1).map(String.init)
                return (n, Option(name: lines.first ?? "", more: lines.count > 1 ? lines[1] : ""))
            }
        }
    }

    var items: [Item]
    var from, to: UInt64
    var isStart, isWorking, canType: Bool
    var question: Question?

    /// What came after this. Anything that wasn't finished comes again.
    mutating func add(_ next: Conversation) {
        // Its log is another one now.
        guard !next.isStart else {
            self = next
            return
        }
        merge(next.items)
        to = max(to, next.to)
        (isWorking, canType, question) = (next.isWorking, next.canType, next.question)
    }

    mutating func addEarlier(_ page: Conversation) {
        let known = Set(items.map(\.id))
        items.insert(contentsOf: page.items.filter { !known.contains($0.id) }, at: 0)
        from = min(from, page.from)
        isStart = page.isStart
    }

    private mutating func merge(_ new: [Item]) {
        for item in new {
            if let i = items.lastIndex(where: { $0.id == item.id }) { items[i] = item } else { items.append(item) }
        }
    }

    static func decode(_ data: Data) throws -> Conversation { try decoder.decode(Conversation.self, from: data) }

    fileprivate static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()
}

/// One agent's conversation, kept fresh while it is looked at, and what the person
/// does in it.
@MainActor
@Observable
final class Talking {
    /// Something to ask the Mac with, over whichever way the app talks to it.
    enum Field: Equatable, Sendable { case text(String), number(UInt64) }
    typealias Ask = @MainActor (_ what: String, _ with: [String: Field]) async throws -> Data

    /// What was asked for in one step, and what came back.
    struct Detail: Decodable, Equatable { var title, asked, cameBack: String }
    /// Sent, and not in the log yet.
    struct Sent: Identifiable, Equatable { let id = UUID(); var text: String; var at = Date() }
    private struct Note: Decodable { var note: String? }

    let agent: String
    private(set) var conversation: Conversation?
    /// Why it can't be read, in words for the person.
    private(set) var problem: String?
    private(set) var sent: [Sent] = []
    private(set) var details: [String: Detail] = [:]
    private(set) var isBusy = false
    private(set) var isReadingEarlier = false
    /// The question that was just answered. It stays on the screen for a moment.
    private(set) var answered: String?
    /// A word about the last thing done, and why it didn't work.
    private(set) var note: String?
    var refusal: String?

    @ObservationIgnored private let ask: Ask
    @ObservationIgnored private let words: @MainActor (any Error) -> String?
    @ObservationIgnored private var isReading = false
    @ObservationIgnored private var answeredAt = Date.distantPast
    /// Whether anybody can see it. Every look has the Mac read a log.
    @ObservationIgnored private let isVisible: @MainActor () -> Bool

    /// `words`: an error for the person. Nil when it is only the connection, which the app shows elsewhere.
    init(agent: String, isVisible: @escaping @MainActor () -> Bool = { true }, ask: @escaping Ask, words: @escaping @MainActor (any Error) -> String?) {
        (self.agent, self.isVisible, self.ask, self.words) = (agent, isVisible, ask, words)
    }

    var question: Conversation.Question? {
        conversation?.question.flatMap { $0.id == answered ? nil : $0 }
    }

    var isWorking: Bool { conversation?.isWorking == true }

    /// For as long as the view that asks is there.
    func follow() async {
        while !Task.isCancelled {
            if conversation == nil || isVisible() { await read() }
            // A Mac that can't is too old to; don't nag it.
            try? await Task.sleep(for: .seconds(problem != nil ? 15 : isWorking || !sent.isEmpty || answered != nil ? 1 : 2))
        }
    }

    func read() async {
        guard !isReading else { return }
        isReading = true
        defer { isReading = false }
        do {
            var with: [String: Field] = ["agent": .text(agent)]
            let before = conversation
            if let before, before.to > 0 { with["after"] = .number(before.to) }
            let page = try Conversation.decode(await ask("talk", with))
            var next = before ?? page
            if with["after"] == nil { next = page } else { next.add(page) }
            settle(next, since: before)
            if next != before { conversation = next }
            if problem != nil { problem = nil }
        } catch {
            if let text = words(error), text != problem { problem = text }
        }
    }

    /// Takes away what was sent once it is in the log.
    private func settle(_ next: Conversation, since before: Conversation?) {
        // The very same can be asked again.
        if answered != nil, next.question?.id != answered || answeredAt.timeIntervalSinceNow < -3 { answered = nil }
        guard !sent.isEmpty else { return }
        let known = Set(before?.items.map(\.id) ?? [])
        for item in next.items where item.by == .you && !known.contains(item.id) {
            if let i = sent.firstIndex(where: { Self.plain($0.text) == Self.plain(item.text) }) { sent.remove(at: i) }
        }
        // A command such as /compact is never said in the log.
        if !next.isWorking { sent.removeAll { $0.at.timeIntervalSinceNow < -15 } }
    }

    private static func plain(_ s: String) -> String { s.split(whereSeparator: \.isWhitespace).joined(separator: " ") }

    func readEarlier() async {
        guard let now = conversation, !now.isStart, !isReadingEarlier else { return }
        isReadingEarlier = true
        defer { isReadingEarlier = false }
        do {
            let page = try Conversation.decode(await ask("talk", ["agent": .text(agent), "before": .number(now.from)]))
            conversation?.addEarlier(page)
        } catch {
            refusal = words(error) ?? refusal
        }
    }

    func detail(of step: Conversation.Step) async {
        do {
            details[step.id] = try Conversation.decoder.decode(Detail.self, from: await ask("talk", ["agent": .text(agent), "step": .text(step.id)]))
        } catch {
            refusal = words(error) ?? "The connection to your Mac was lost. Try again."
        }
    }

    /// True when it went.
    func say(_ text: String) async -> Bool {
        let isAnswer = question?.takesWords == true
        guard await act("say", ["agent": .text(agent), "text": .text(text)]) else { return false }
        if isAnswer { hide(conversation?.question) } else { sent.append(Sent(text: text)) }
        await read()
        return true
    }

    func stop() async {
        if await act("stop", ["agent": .text(agent)]) { await read() }
    }

    func choose(_ place: Int, of question: Conversation.Question) async {
        guard await act("answer", ["agent": .text(agent), "question": .text(question.id), "option": .number(UInt64(place))]) else { return }
        hide(question)
        await read()
    }

    private func hide(_ question: Conversation.Question?) { (answered, answeredAt) = (question?.id, Date()) }

    private func act(_ what: String, _ with: [String: Field]) async -> Bool {
        guard !isBusy else { return false }
        isBusy = true
        defer { isBusy = false }
        do {
            let note = try JSONDecoder().decode(Note.self, from: await ask(what, with)).note ?? ""
            self.note = note.isEmpty ? nil : note
            refusal = nil
            return true
        } catch {
            refusal = words(error) ?? "The connection to your Mac was lost. Try again."
            return false
        }
    }
}
