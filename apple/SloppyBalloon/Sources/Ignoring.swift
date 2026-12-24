// Ignoring and reporting people, as Apple asks of apps with what people write (guideline 1.2)
// and as the Linux app does: IRC by nick!user@host masks of the network (the core keeps out
// what they send from then on; here what is there already is hidden), The Lounge by its own
// /ignore, Matrix by the account's ignore list, and reporting a message to the homeserver.
import BalloonCore
import Foundation

extension AppModel {
    /// Talk, from someone else: what ignoring hides.
    private func said(_ line: Line) -> Bool {
        !line.own && isTalk(line)
    }

    private func isMatrix(_ network: UInt64) -> Bool {
        if case .matrix = backend(ofNetwork: network)?.1 { return true }
        return false
    }

    private func isIrc(_ network: UInt64) -> Bool {
        if case .irc = backend(ofNetwork: network)?.1 { return true }
        return false
    }

    private func lower(_ network: UInt64, _ text: String) -> String {
        session.isupport(network: network)?.lower(s: text) ?? text.lowercased()
    }

    /// Whether line, in buffer, is someone's the user ignores.
    func hides(_ line: Line, _ buffer: UInt64) -> Bool {
        guard said(line), let network = bufs[buffer]?.info.network,
            let id = nets[network]?.configId
        else { return false }
        if isMatrix(network) {
            guard let users = matrixIgnored[id], !users.isEmpty else { return false }
            return line.tags["account"].map(users.contains) ?? false
        }
        guard isIrc(network), let masks = config(id)?["ignore"] as? [String], !masks.isEmpty else {
            return false
        }
        let host = members[buffer]?.first { lower(network, $0.nick) == lower(network, line.nick) }?.host
        return Self.ignored(masks, "\(line.nick)!\(host ?? "*@*")") { self.lower(network, $0) }
    }

    /// Whether nick in buffer is ignored.
    func isIgnored(_ buffer: UInt64, _ nick: String) -> Bool {
        guard let network = bufs[buffer]?.info.network, let id = nets[network]?.configId else { return false }
        let member = members[buffer]?.first { lower(network, $0.nick) == lower(network, nick) }
        if isIrc(network) {
            let masks = config(id)?["ignore"] as? [String] ?? []
            return Self.ignored(masks, "\(nick)!\(member?.host ?? "*@*")") { self.lower(network, $0) }
        }
        return matrixIgnored[id]?.contains(member?.account ?? nick) ?? false
    }

    /// Who a network ignores: IRC masks, or Matrix user ids (The Lounge keeps its own list).
    func ignoredList(_ network: UInt64) -> [String] {
        guard let id = nets[network]?.configId else { return [] }
        if isMatrix(network) { return matrixIgnored[id] ?? [] }
        return config(id)?["ignore"] as? [String] ?? []
    }

    /// Whether the user is an operator (or half-op) in buffer: as on Linux, ranked against the
    /// network's prefixes.
    func amOperator(_ buffer: UInt64) -> Bool {
        guard let network = bufs[buffer]?.info.network, isIrc(network) || isLounge(network),
            let isup = session.isupport(network: network)
        else { return false }
        let chars = isup.prefixChars()
        let opRank = UInt32(chars.firstIndex(of: "%").map { chars.distance(from: chars.startIndex, to: $0) }
            ?? chars.firstIndex(of: "@").map { chars.distance(from: chars.startIndex, to: $0) } ?? 0)
        let me = myNick(network)
        guard let mine = members[buffer]?.first(where: { lower(network, $0.nick) == lower(network, me) }) else { return false }
        return !mine.prefix.isEmpty && isup.rank(prefixes: mine.prefix) <= opRank
    }

    private func isLounge(_ network: UInt64) -> Bool {
        if case .lounge = backend(ofNetwork: network)?.1 { return true }
        return false
    }

    /// Whether the network's ignore list is ours to show (not The Lounge's).
    func canListIgnored(_ network: UInt64) -> Bool { isIrc(network) || isMatrix(network) }

    /// Ignore nick (or a mask, or a user id) in buffer, or stop.
    func ignore(_ buffer: UInt64, _ nick: String, _ on: Bool) {
        guard let network = bufs[buffer]?.info.network else { return }
        if case .matrix(let a) = backend(ofNetwork: network)?.1 {
            let user = members[buffer]?.first { $0.nick == nick }?.account ?? nick
            a.ignoreUser(buffer: buffer, who: user, on: on)
        } else {
            input(buffer, "/\(on ? "" : "un")ignore \(nick)")
        }
    }

    /// Whether messages in buffer can be reported to someone who can act on them (Matrix:
    /// the homeserver's administrators).
    func canReport(_ buffer: UInt64) -> Bool {
        guard let network = bufs[buffer]?.info.network else { return false }
        return isMatrix(network)
    }

    func report(_ buffer: UInt64, _ line: Line, _ reason: String) {
        if case .matrix(let a) = backend(ofBuffer: buffer)?.1, !line.msgid.isEmpty {
            a.report(buffer: buffer, msgid: line.msgid, reason: reason)
        }
    }

    /// Whether someone (nick!user@host) fits one of masks: as the core's ignore::ignored.
    static func ignored(_ masks: [String], _ prefix: String, _ lower: (String) -> String) -> Bool {
        if masks.isEmpty || prefix.isEmpty { return false }
        let who = Array(lower(maskFor(prefix)))
        return masks.contains { glob(Array(lower(maskFor($0))), who) }
    }

    /// A bare nick is nick!*@*, a missing part *: as the core's ignore::mask_for.
    static func maskFor(_ arg: String) -> String {
        let arg = arg.trimmingCharacters(in: .whitespaces)
        guard arg.contains("!") || arg.contains("@") else { return "\(arg)!*@*" }
        func split(_ s: String, _ c: Character) -> (String, String)? {
            guard let i = s.firstIndex(of: c) else { return nil }
            return (String(s[..<i]), String(s[s.index(after: i)...]))
        }
        let (nick, rest) = split(arg, "!") ?? ("*", arg)
        let (user, host) = split(rest, "@") ?? (rest, "*")
        let part = { (p: String) in p.isEmpty ? "*" : p }
        return "\(part(nick))!\(part(user))@\(part(host))"
    }

    /// * any run of characters, ? any one.
    static func glob(_ p: [Character], _ t: [Character]) -> Bool {
        var (pi, ti) = (0, 0)
        var star: (Int, Int)?
        while ti < t.count {
            if pi < p.count && (p[pi] == "?" || p[pi] == t[ti]) {
                pi += 1
                ti += 1
            } else if pi < p.count && p[pi] == "*" {
                star = (pi, ti)
                pi += 1
            } else if let (sp, st) = star {
                pi = sp + 1
                ti = st + 1
                star = (sp, st + 1)
            } else {
                return false
            }
        }
        return p[pi...].allSatisfy { $0 == "*" }
    }
}
