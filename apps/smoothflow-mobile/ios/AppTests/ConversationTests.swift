@testable import SmoothFlow
import XCTest

@MainActor
final class ConversationTests: XCTestCase {
    private func page(_ items: [(String, String, String)], from: Int = 0, to: Int, isStart: Bool = false, isWorking: Bool = false, question: String = "") -> Data {
        let items = items.map { #"{"id":"\#($0.0)","by":"\#($0.1)","text":"\#($0.2)"}"# }.joined(separator: ",")
        return Data(#"{"items":[\#(items)],"from":\#(from),"to":\#(to),"is_start":\#(isStart),"is_working":\#(isWorking),"can_type":true\#(question)}"#.utf8)
    }

    /// Answers in turn, and keeps what was asked.
    private final class Mac {
        var answers: [Result<Data, BoardStore.Refusal>]
        var asked: [(what: String, with: [String: Talking.Field])] = []
        init(_ answers: [Result<Data, BoardStore.Refusal>]) { self.answers = answers }

        @MainActor
        func talking() -> Talking {
            Talking(agent: "ada") { what, with in
                self.asked.append((what, with))
                return try self.answers.removeFirst().get()
            } words: { ($0 as? BoardStore.Refusal)?.text }
        }
    }

    private func told(_ t: Talking) -> [String] { t.conversation?.items.map { "\($0.by.rawValue): \($0.text)" } ?? [] }

    func testWhatIsNewIsAddedAndWhatWasUnfinishedIsReplaced() async {
        let mac = Mac([
            .success(page([("0", "you", "hi"), ("10", "work", "Ran a command")], from: 0, to: 10, isWorking: true)),
            .success(page([("10", "work", "Ran 2 commands"), ("30", "agent", "Done")], from: 10, to: 40)),
            .success(page([], from: 40, to: 40)),
        ])
        let t = mac.talking()
        for _ in 1 ... 3 { await t.read() }
        XCTAssertEqual(told(t), ["you: hi", "work: Ran 2 commands", "agent: Done"])
        XCTAssertFalse(t.isWorking)
        XCTAssertEqual(mac.asked.map { $0.with["after"] }, [nil, .number(10), .number(40)])
    }

    func testAnotherLogStartsAnew() async {
        let mac = Mac([.success(page([("0", "you", "old")], to: 10)), .success(page([("0", "you", "new")], to: 5, isStart: true))])
        let t = mac.talking()
        for _ in 1 ... 2 { await t.read() }
        XCTAssertEqual(told(t), ["you: new"])
    }

    func testEarlierGoesBeforeAndOnlyOnce() async {
        let mac = Mac([
            .success(page([("50", "you", "b")], from: 50, to: 60)),
            .success(page([("0", "you", "a"), ("50", "you", "b")], from: 0, to: 50, isStart: true)),
        ])
        let t = mac.talking()
        await t.read()
        await t.readEarlier()
        await t.readEarlier()
        XCTAssertEqual(told(t), ["you: a", "you: b"])
        XCTAssertEqual(mac.asked.map { $0.with["before"] }, [nil, .number(50)], "the start is there")
        XCTAssertEqual(t.conversation?.to, 60)
    }

    func testWhatIsSentShowsUntilItIsInTheLog() async {
        let mac = Mac([
            .success(page([("0", "you", "go on")], to: 10)), .success(Data(#"{"note":""}"#.utf8)), .success(page([], from: 10, to: 10)),
            .success(page([("10", "you", "go  on\\n")], from: 10, to: 20, isWorking: true)),
        ])
        let t = mac.talking()
        await t.read()
        let isSent = await t.say("go on")
        XCTAssertTrue(isSent)
        XCTAssertEqual(t.sent.map(\.text), ["go on"], "the same words from before aren't it")
        await t.read()
        XCTAssertEqual(t.sent, [])
        XCTAssertEqual(mac.asked[1].with, ["agent": .text("ada"), "text": .text("go on")])
    }

    func testAnAnswerGoesToTheQuestionThatWasShown() async throws {
        let asks = #","question":{"id":"q","text":"Which?","options":["Redis\nShared\nby all","Type something","Chat about this"],"takes_words":true}"#
        let mac = Mac([
            .success(page([], to: 10, question: asks.replacingOccurrences(of: "\n", with: "\\n"))), .success(Data("{}".utf8)), .success(page([], from: 10, to: 10, question: asks.replacingOccurrences(of: "\n", with: "\\n"))),
            .success(page([], from: 10, to: 10)),
        ])
        let t = mac.talking()
        await t.read()
        let question = try XCTUnwrap(t.question)
        XCTAssertEqual(question.choices.map(\.place), [0, 2], "words of one's own go in the composer")
        XCTAssertEqual(question.choices[0].option, .init(name: "Redis", more: "Shared\nby all"))
        await t.choose(2, of: question)
        XCTAssertNil(t.question, "gone at once, though the screen still shows it")
        XCTAssertEqual(mac.asked[1].with, ["agent": .text("ada"), "question": .text("q"), "option": .number(2)])
        await t.read()
        XCTAssertNil(t.question)
    }

    func testFilesFromThePhoneGoByTheirNames() {
        let (words, files) = Conversation.parts(of: "Look at /this\n/Users/you/.smooth/phone-files/A1/Photo-1.jpg\n/Users/you/.smooth/phone-files/B2/My notes.pdf")
        XCTAssertEqual([words] + files, ["Look at /this", "Photo-1.jpg", "My notes.pdf"])
        XCTAssertEqual(Conversation.parts(of: "/compact").words, "/compact")
    }

    func testWhyItDidNotWork() async {
        let mac = Mac([.failure(.init(text: "Update Smooth on it.")), .success(page([], to: 10)), .failure(.init(text: "ada asks something first"))])
        let t = mac.talking()
        await t.read()
        XCTAssertEqual(t.problem, "Update Smooth on it.")
        await t.read()
        XCTAssertNil(t.problem)
        let isSent = await t.say("hm")
        XCTAssertFalse(isSent)
        XCTAssertEqual(t.refusal, "ada asks something first")
        XCTAssertEqual(t.sent, [])
    }
}
