// A buffer's comic: the core's engine turns its lines into panels, the renderer draws them.
import BalloonCore
import CoreGraphics
import Foundation
import Observation

/// The panels the engine made or changed during a call, collected (it calls on our thread).
final class Heard: ComicListener, @unchecked Sendable {
    let session: Session
    let buffer: UInt64
    private let lock = NSLock()
    private var made: [(Panel, Bool)] = []

    init(session: Session, buffer: UInt64) {
        self.session = session
        self.buffer = buffer
    }

    func onPanel(panel: Panel, new: Bool) {
        lock.lock()
        made.append((panel, new))
        lock.unlock()
    }

    func isMember(nick: String) -> Bool {
        let n = nick.lowercased()
        return session.members(buffer: buffer).contains { $0.nick.lowercased() == n }
    }

    func take() -> [(Panel, Bool)] {
        lock.lock()
        defer { lock.unlock() }
        let m = made
        made = []
        return m
    }
}

@MainActor
@Observable
final class ComicBuf {
    let buffer: UInt64
    let network: UInt64
    @ObservationIgnored let comic: Comic
    @ObservationIgnored private let heard: Heard
    var panels: [Panel] = []
    /// goes up when the panels are to be drawn anew (another background)
    var restyled = 0
    /// counts the times the strip was drawn anew from the lines (older ones came, say)
    var replays = 0
    /// the panels on the screen now (their seq), and in how many columns: what "save as a
    /// picture" saves
    @ObservationIgnored var onScreen: Set<UInt64> = []
    @ObservationIgnored var columns = 2

    init(model: AppModel, buffer: UInt64, network: UInt64) {
        self.buffer = buffer
        self.network = network
        heard = Heard(session: model.session, buffer: buffer)
        comic = Comic(
            cast: model.cast, art: model.art, font: model.comicFont, size: model.comicSize,
            extraRules: model.bool("extra_rules"), listener: heard)
        model.cast.addSelfNick(nick: model.myNick(network))
    }

    /// The comic made again from the buffer's lines.
    func replay(_ model: AppModel) {
        replays += 1
        comic.clear()
        _ = heard.take()
        panels = []
        let lines = model.lines[buffer] ?? []
        if !(model.members[buffer] ?? []).isEmpty || !lines.isEmpty { title(model) }
        for l in lines { feed(l, model) }
        drain()
    }

    func clear() {
        comic.clear()
        _ = heard.take()
        panels = []
    }

    func titleIfNew(_ model: AppModel) {
        if panels.isEmpty {
            title(model)
            drain()
        }
    }

    private func title(_ model: AppModel) {
        let me = model.myNick(network)
        let isup = model.session.isupport(network: network)
        let members = (model.members[buffer] ?? []).sorted {
            let (a, b) = (isup?.rank(prefixes: $0.prefix) ?? 99, isup?.rank(prefixes: $1.prefix) ?? 99)
            return a != b ? a < b : $0.nick.lowercased() < $1.nick.lowercased()
        }
        let nicks = [me] + members.map(\.nick).filter { $0 != me }
        let name = model.bufs[buffer]?.name ?? ""
        comic.title(channel: name, nicks: nicks, when: 0)
    }

    func add(_ line: Line, _ model: AppModel) {
        if panels.isEmpty { title(model) }
        feed(line, model)
        drain()
    }

    /// A line changed (edited, deleted, reactions): its balloons anew.
    func changed(_ line: Line) {
        comic.update(
            msgid: String(line.id), raw: line.text, edited: line.edited, deleted: line.deleted,
            reactions: Self.stickers(line), quote: "", thread: Self.threadSticker(line))
        drain()
    }

    private func feed(_ line: Line, _ model: AppModel) {
        let when = line.time
        if model.hides(line, buffer) { return }
        let text = model.words(line, buffer)
        switch line.kind {
        case .privmsg, .action:
            if line.kind == .privmsg, let name = Self.appearsAs(line.text) {
                if let got = model.cast.setLook(nick: line.nick, name: name) {
                    comic.relook(nick: line.nick, look: got)
                    if !line.own {
                        comic.event(
                            text: trf("{nick} appears as {name}", ["nick": line.nick, "name": got.capitalized]),
                            when: when)
                    }
                }
                return
            }
            // a deleted or undecryptable message still gets its balloon, scribbled out or
            // saying so; the balloons know their line (by id) to change later
            let said =
                line.deleted ? "xxxxxxxxxxxx" : line.code == "undecryptable" ? (text ?? "") : line.text
            var to = ""
            var quote = ""
            if let q = line.reply, !q.text.isEmpty {
                to = q.nick
                quote = Self.quoteOf(q)
            }
            comic.sayLine(
                nick: line.nick, raw: said, action: line.kind == .action, when: when, hl: line.highlight,
                msgid: String(line.id), replyTo: to, quote: quote)
            if line.edited || line.deleted || !line.reactions.isEmpty || line.threadReplies > 0 {
                comic.update(
                    msgid: String(line.id), raw: line.text, edited: line.edited, deleted: line.deleted,
                    reactions: Self.stickers(line), quote: "", thread: Self.threadSticker(line))
            }
            // through our own server: no other site learns of it, so always
            if Media.shows(line) {
                comic.image(nick: line.nick, url: Media.url(buffer, line.msgid), when: when)
            }
            if model.bool("image_previews"), !line.deleted {
                for url in AppModel.imageLinks(line.text) { comic.image(nick: line.nick, url: url, when: when) }
            }
        case .notice where !line.nick.isEmpty:
            let t = line.text.hasPrefix("(") ? line.text : "(\(line.text))"
            comic.say(nick: line.nick, raw: t, action: false, when: when, hl: false)
        case .join, .part, .quit, .nick:
            if let text, !(line.own && line.kind == .join) { comic.event(text: text, when: when) }
        case .kick, .topic:
            if let text { comic.event(text: text, when: when) }
        default:
            break
        }
    }

    /// The panels the engine made or changed: into the list.
    private func drain() {
        let made = heard.take()
        if made.isEmpty { return }
        var list = panels
        for (p, new) in made {
            if new || list.isEmpty {
                list.append(p)
            } else if let i = list.lastIndex(where: { $0.seq == p.seq }) {
                list[i] = p
            } else {
                list.append(p)
            }
        }
        if list.count > 600 { list.removeFirst(list.count - 600) }
        panels = list
    }

    /// "#appears as name" (what /appear says): the character someone wants to be. As the
    /// core's comic::text::appears_as.
    static func appearsAs(_ text: String) -> String? {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let m = t.wholeMatch(of: /(?i)#\s*appears\s+as\s+([A-Za-z0-9_\-]+)\.?\s*/) else { return nil }
        return String(m.1).lowercased()
    }

    static func stickers(_ line: Line) -> [String] {
        line.reactions.map { $0.count > 1 ? "\($0.key) \($0.count)" : $0.key }
    }

    static let threadLink = "balloon-thread:"

    static func threadSticker(_ line: Line) -> Link? {
        guard line.threadReplies > 0, !line.msgid.isEmpty else { return nil }
        return Link(label: "💬 \(line.threadReplies)", url: threadLink + line.msgid)
    }

    /// What an answer quotes, in short: "alice: who left the…".
    static func quoteOf(_ q: Quote) -> String {
        let t = strip(text: q.text).split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return q.nick.isEmpty ? t : "\(q.nick): \(t)"
    }
}

/// A drawing of the core's (premultiplied BGRA) as an image.
func cgImage(_ d: Drawing) -> CGImage? {
    let (w, h) = (Int(d.width), Int(d.height))
    guard let provider = CGDataProvider(data: d.bgra as CFData) else { return nil }
    let info = CGBitmapInfo(
        rawValue: CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue)
    return CGImage(
        width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
        space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: info, provider: provider, decode: nil,
        shouldInterpolate: true, intent: .defaultIntent)
}
