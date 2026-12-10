import Foundation
import Testing
@testable import AidokuRunner

struct ChapterReplay {
    @Test func replay() async throws {
        let root = URL(fileURLWithPath: ProcessInfo.processInfo.environment["REPLAY_ROOT"]!)
        let wasm = try Data(contentsOf: root.appendingPathComponent("reader.wasm"))
        let chapter = try Data(contentsOf: root.appendingPathComponent("chapter.html"))
        let script = try Data(contentsOf: root.appendingPathComponent("chapterlog.js"))
        let runner = try await Interpreter(sourceKey: "test.bili", bytes: Array(wasm), config: .init(requestHandler: { request in
            let url = try #require(request.url)
            let body: Data
            if url.path == "/novel/2858/175519.html" { body = chapter }
            else if url.lastPathComponent == "chapterlog.js" { body = script }
            else { throw URLError(.badURL) }
            return (body, HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!)
        }))
        let pages = try await runner.getPageList(manga: .init(sourceKey: "test.bili", key: "2858", title: ""), chapter: .init(key: "175519"))
        try #require(pages.count == 1)
        guard case let .text(text) = pages[0].content else { Issue.record("missing text page"); return }
        #expect(text.hasPrefix("承蒙大家关照"))
        #expect(text.count > 300)
        let parsed = try AttributedString(markdown: text)
        #expect(String(parsed.characters).contains("友麻碧"))
        print("Decoded \(text.count) characters from production export")
    }
}
