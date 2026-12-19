// The core works from Swift: the version, and drawing a comic panel with the real art.
import Foundation
import XCTest

@testable import BalloonCore

final class Heard: ComicListener, @unchecked Sendable {
    func onPanel(panel: Panel, new: Bool) {}
    func isMember(nick: String) -> Bool { ["alice", "bob"].contains(nick) }
}

final class CoreTests: XCTestCase {
    // the repository's data/art, from this file's place in it
    let artDir = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()  // BalloonCoreTests
        .deletingLastPathComponent()  // Tests
        .deletingLastPathComponent()  // BalloonCore
        .deletingLastPathComponent()  // apple
        .deletingLastPathComponent()  // the repository
        .appendingPathComponent("data/art").path

    func testVersion() {
        XCTAssertFalse(coreVersion().isEmpty)
    }

    func testComic() throws {
        let art = ArtLibrary(root: artDir)
        XCTAssertGreaterThan(art.names().count, 10)
        let cast = Cast(names: art.names(), selfLook: nil)
        cast.addSelfNick(nick: "me")
        let comic = Comic(
            cast: cast, art: art, font: "Comic Relief", size: 11, extraRules: true,
            listener: Heard())
        comic.title(channel: "#test", nicks: ["alice", "bob"], when: 0)
        comic.say(nick: "alice", raw: "hello bob", action: false, when: 0, hl: false)
        comic.say(nick: "bob", raw: "HI ALICE :)", action: false, when: 0, hl: false)
        let panels = comic.panels()
        XCTAssertEqual(panels.count, 2)

        let renderer = ComicRenderer(
            art: art, font: "Comic Relief", size: 11,
            theme: ComicTheme(ink: [0, 0, 0], paper: [1, 1, 1], tag: [0.35, 0.35, 0.35], invert: false),
            background: nil, nameTags: true,
            words: ComicWords(
                starring: "Starring", shares: "{nick} shares:", loading: "Loading…",
                noPicture: "No picture"))
        let drawing = try XCTUnwrap(
            renderer.panel(panel: panels[1], width: 300, height: 300, picture: nil, loading: false))
        XCTAssertEqual(drawing.width, 300)
        XCTAssertEqual(drawing.bgra.count, 300 * 300 * 4)
        // more than a blank page
        XCTAssertGreaterThan(Set(drawing.bgra).count, 50)
    }
}
