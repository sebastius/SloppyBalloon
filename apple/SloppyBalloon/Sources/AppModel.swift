// What the app knows: the settings, the core's session with its networks and buffers, the
// backends (IRC, The Lounge, Matrix) and each buffer's comic. The core tells every change
// through its listeners, on its own threads; they come here on the main queue, in order.
import BalloonCore
import Foundation
import Observation
import SwiftUI
import UserNotifications

enum Backend {
    case irc(IrcNetwork)
    case lounge(LoungeAccount)
    case matrix(MatrixAccount)
}

/// A network as the app shows it.
struct Net: Identifiable {
    var info: NetworkInfo
    /// the id of its entry in the settings
    var configId: String
    /// how its backend is doing, in words ("" when connected)
    var status = ""
    var error = false
    var id: UInt64 { info.id }
}

/// A buffer as the app shows it.
struct Buf: Identifiable {
    var info: BufferInfo
    var unread: UInt32 = 0
    var highlights: UInt32 = 0
    var id: UInt64 { info.id }
    var name: String { info.title.isEmpty ? info.name : info.title }
}

/// The Matrix keys of an account, as the core told them.
struct Security {
    var recovery = "unknown"
    var verified = false
}

/// A device being verified.
struct Verification: Identifiable {
    var flow: String
    var configId: String
    var user: String
    var device: String
    var state: String
    var emojis: [String]
    var reason: String
    var id: String { flow }
}

@MainActor
@Observable
final class AppModel {
    let settings: BalloonCore.Settings
    let keychain = Keychain()
    @ObservationIgnored private(set) var session: Session!
    let art: ArtLibrary
    let cast: Cast

    var nets: [UInt64: Net] = [:]
    /// counts the changes to the settings (the core's settings are not observed by SwiftUI)
    var settingsChanged = 0
    var showingSettings = false
    var addingNetwork = false
    /// the list of mentions asked for (its button, or the Mac's menu)
    var mentionsWanted = false
    /// per account: what it is doing, or what went wrong (shown while it has no networks)
    var accountState: [String: (text: String, error: Bool)] = [:]
    var bufs: [UInt64: Buf] = [:]
    var lines: [UInt64: [Line]] = [:]
    var typing: [UInt64: [String]] = [:]
    var members: [UInt64: [Member]] = [:]
    /// the windows (an iPad or a Mac can have several, the iPhone Duo one on each screen), each
    /// with the buffer it shows; and the one the user used last
    @ObservationIgnored var panes: [Pane] = []
    var pane: Pane?

    /// The buffer shown in the window used last: what the app opens by itself (a /query, a
    /// notification, a shortcut) goes there.
    var selected: UInt64? {
        get { pane?.selected }
        set {
            if pane == nil { pane = Pane(model: self) }
            pane?.selected = newValue
        }
    }

    /// Whether some window shows buffer.
    func isShown(_ buffer: UInt64) -> Bool { panes.contains { $0.selected == buffer } || pane?.selected == buffer }

    /// A window opened buffer: what was unread there is read now.
    func shown(_ buffer: UInt64) { opened(buffer) }
    /// per buffer: comic (true) or text
    var comicView: [UInt64: Bool] = [:]
    var security: [String: Security] = [:]
    var verification: Verification?
    /// a recovery key the user must write down
    var recoveryKey: String?
    /// a Matrix login in the browser
    var loginURL: URL?
    var foundRooms: [PublicRoom] = []
    var roomsError = ""
    var whois: WhoisInfo?
    /// a message for the user (errors that are not about one network)
    var alert: String?
    /// a Matrix account (its settings id) whose session ended, and why: sign in again?
    var endedSession: (id: String, text: String)?
    /// the people each Matrix account ignores (user ids), by settings id
    var matrixIgnored: [String: [String]] = [:]
    var mentions: [Mention] = []
    /// a Matrix account (its settings id) whose encrypted messages are locked here: ask how
    var unlocking: String?
    @ObservationIgnored var askedKeys: Set<String> = []
    var bans: [UInt64: [Ban]] = [:]
    var channels: [UInt64: [ChannelInfo]] = [:]
    /// nicks whose WHOIS the user asked for (lower case): their answer is shown
    @ObservationIgnored var whoisWanted: Set<String> = []
    /// pictures and link previews, by url
    var previews: [String: Loaded] = [:]
    @ObservationIgnored var previewsAsked: Set<String> = []
    var mentionsUnseen = 0
    var showingMentions = false
    @ObservationIgnored let notifier = Notifier()

    @ObservationIgnored private var backends: [String: Backend] = [:]
    /// accounts whose login was refused: not tried again when the app comes back, only after
    /// the network is changed (the same password would be refused again)
    @ObservationIgnored private var refused: Set<String> = []
    @ObservationIgnored private var comics: [UInt64: ComicBuf] = [:]
    @ObservationIgnored private var renderers: [String: ComicRenderer] = [:]
    /// drawn comic panels, at most about 200 MB of them
    @ObservationIgnored let panelImages: NSCache<NSString, PanelImage> = {
        let c = NSCache<NSString, PanelImage>()
        c.totalCostLimit = 200 << 20
        return c
    }()
    /// a ban list asked for with /banlist, to show
    var showingBans: UInt64?
    @ObservationIgnored private var started = false

    static let maxLines = 5000

    init() {
        let dir = Self.dataDir
        settings = BalloonCore.Settings.open(
            path: dir.appendingPathComponent("settings.json").path, secrets: keychain)
        I18n.set(Self.string(settings, "language"))
        let root = Bundle.main.url(forResource: "art", withExtension: nil)?.path ?? ""
        art = ArtLibrary(root: root)
        let names = art.names()
        let me = Self.string(settings, "my_character")
        cast = Cast(names: names, selfLook: names.contains(me) ? me : nil)
        session = Session(listener: ToMain { [weak self] e in self?.onModel(e) })
        notifier.model = self
        UNUserNotificationCenter.current().delegate = notifier
    }

    // ------------------------------------------------------------ settings

    static func string(_ s: BalloonCore.Settings, _ key: String) -> String {
        (try? JSONSerialization.jsonObject(with: Data(s.get(key: key).utf8), options: .fragmentsAllowed))
            as? String ?? ""
    }

    func value(_ key: String) -> Any? {
        // read here, so a view that shows a setting is drawn again when it changes
        _ = settingsChanged
        return try? JSONSerialization.jsonObject(with: Data(settings.get(key: key).utf8), options: .fragmentsAllowed)
    }

    func string(_ key: String) -> String { value(key) as? String ?? "" }
    func bool(_ key: String) -> Bool { value(key) as? Bool ?? false }
    func double(_ key: String) -> Double { (value(key) as? NSNumber)?.doubleValue ?? 0 }

    func set(_ key: String, _ value: Any) {
        guard let data = try? JSONSerialization.data(withJSONObject: value, options: .fragmentsAllowed),
            let text = String(data: data, encoding: .utf8)
        else { return }
        if (try? settings.set(key: key, value: text)) == true {
            settingsChanged += 1
            save()
        }
    }

    func save() {
        do { try settings.save() } catch { alert = trf("Could not save the settings: {e}", ["e": "\(error)"]) }
    }

    /// The networks in the settings.
    var configs: [[String: Any]] { value("networks") as? [[String: Any]] ?? [] }

    func config(_ id: String) -> [String: Any]? { configs.first { $0["id"] as? String == id } }

    /// The networks are read, changed and written by one at a time (a renewed Matrix session
    /// is kept from the core's thread).
    nonisolated static let editing = NSLock()

    func editConfig(_ id: String, _ change: (inout [String: Any]) -> Void) {
        Self.editing.withLock {
            var all = configs
            guard let i = all.firstIndex(where: { $0["id"] as? String == id }) else { return }
            change(&all[i])
            set("networks", all)
        }
    }

    /// Signed in, or the tokens renewed: the session from now on, not the password. Kept at
    /// once, on the core's thread: the old refresh token is used up, and if the app ended
    /// before keeping the new one the server would see the old one used again and end the
    /// session.
    nonisolated static func keepSession(_ settings: BalloonCore.Settings, _ id: String, _ session: String) {
        editing.withLock {
            guard
                var all = (try? JSONSerialization.jsonObject(with: Data(settings.get(key: "networks").utf8)))
                    as? [[String: Any]],
                let i = all.firstIndex(where: { $0["id"] as? String == id })
            else { return }
            all[i]["session"] = session
            all[i]["password"] = ""
            guard let data = try? JSONSerialization.data(withJSONObject: all),
                let text = String(data: data, encoding: .utf8),
                (try? settings.set(key: "networks", value: text)) == true
            else { return }
            do { try settings.save() } catch { NSLog("keeping the Matrix session: \(error)") }
        }
    }

    // ------------------------------------------------------------ backends

    /// Connect the networks in the settings (once).
    func start() {
        guard !started else { return }
        started = true
        for cfg in configs { startBackend(cfg) }
        if !configs.isEmpty { askToNotify() }
        #if DEBUG
            // to try signing in again in the simulator: -ended "account" shows the question,
            // -signInAgain "account" does what its button does
            let named = { (key: String) in
                UserDefaults.standard.string(forKey: key).flatMap { name in
                    self.configs.first { $0["name"] as? String == name }?["id"] as? String
                }
            }
            if let id = named("ended") { endedSession = (id, tr("Your session has ended.")) }
            if let id = named("signInAgain") { signInAgain(id) }
        #endif
    }

    func addNetwork(_ cfg: [String: Any]) {
        var cfg = cfg
        let id = String(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(12)).lowercased()
        cfg["id"] = id
        Self.editing.withLock { set("networks", configs + [cfg]) }
        if let saved = config(id) { startBackend(saved) }
        askToNotify()
    }

    /// The network changed in the settings: its backend anew.
    func changeNetwork(_ id: String, _ cfg: [String: Any]) {
        editConfig(id) { n in n.merge(cfg) { _, new in new } }
        stopBackend(id)
        if let saved = config(id) { startBackend(saved) }
    }

    /// A Matrix account signed in anew: its session forgotten, so the server asks again (in
    /// the browser, or with the password the user gives). The core starts it with a clean
    /// store.
    func signInAgain(_ id: String) {
        if endedSession?.id == id { endedSession = nil }
        changeNetwork(id, ["session": ""])
    }

    func removeNetwork(_ id: String) {
        stopBackend(id)
        accountState[id] = nil
        Self.editing.withLock { set("networks", configs.filter { $0["id"] as? String != id }) }
        keychain.clearAll(network: id)
        try? FileManager.default.removeItem(at: Self.matrixStore(id))
    }

    /// Settings the IRC networks use (motd, highlight words): to each of them again.
    func restartIrcConfigs() {
        for (id, b) in backends {
            if case .irc(let n) = b, let cfg = config(id) { n.setConfig(config: ircConfig(cfg)) }
        }
    }

    func backend(ofNetwork network: UInt64) -> (String, Backend)? {
        guard let id = nets[network]?.configId, let b = backends[id] else { return nil }
        return (id, b)
    }

    func backend(ofBuffer buffer: UInt64) -> (String, Backend)? {
        guard let n = bufs[buffer]?.info.network else { return nil }
        return backend(ofNetwork: n)
    }

    private func startBackend(_ cfg: [String: Any]) {
        let s = { (k: String) in cfg[k] as? String ?? "" }
        let opt = { (k: String) in s(k).isEmpty ? nil : s(k) }
        let flag = { (k: String, d: Bool) in cfg[k] as? Bool ?? d }
        let id = s("id")
        let autoconnect = flag("autoconnect", true)
        refused.remove(id)
        switch s("type") {
        case "lounge":
            let config = LoungeConfig(
                url: s("url"), user: s("user"), password: opt("password"), token: opt("token"),
                verifyTls: flag("verify_tls", true), quietAfterSecs: 90)
            let a = LoungeAccount(
                session: session, config: config,
                listener: LoungeToMain { [weak self] e in self?.onLounge(id, e) })
            backends[id] = .lounge(a)
            if autoconnect { a.connect() }
        case "matrix":
            let settings = settings
            let a = MatrixAccount(
                session: session, config: matrixConfig(cfg),
                listener: MatrixToMain(keep: { Self.keepSession(settings, id, $0) }) { [weak self] e in
                    self?.onMatrix(id, e)
                })
            backends[id] = .matrix(a)
            claim(a.network(), id)
            if autoconnect { a.connect() }
        default:
            let n = IrcNetwork(session: session, config: ircConfig(cfg))
            backends[id] = .irc(n)
            claim(n.id(), id)
            if autoconnect { n.connect() }
        }
    }

    /// A network that came before its backend was known (the backend made it in its init).
    private func claim(_ network: UInt64, _ id: String) {
        if nets[network] == nil, let info = session.networks().first(where: { $0.id == network }) {
            nets[network] = Net(info: info, configId: id)
            for b in session.buffers(network: network) { bufferAdded(b) }
        }
        nets[network]?.configId = id
    }

    private func stopBackend(_ id: String) {
        guard let b = backends.removeValue(forKey: id) else { return }
        switch b {
        case .irc(let n):
            n.disconnect(reason: "Sloppy Balloon", reconnect: false)
            n.remove()
        case .lounge(let a):
            a.disconnect(reconnect: false)
            a.remove()
        case .matrix(let a):
            a.remove()
        }
        for n in nets.values where n.configId == id { dropNetwork(n.id) }
    }

    private func dropNetwork(_ network: UInt64) {
        nets.removeValue(forKey: network)
        for b in bufs.values where b.info.network == network { dropBuffer(b.id) }
    }

    private func dropBuffer(_ buffer: UInt64) {
        bufs.removeValue(forKey: buffer)
        lines.removeValue(forKey: buffer)
        members.removeValue(forKey: buffer)
        typing.removeValue(forKey: buffer)
        comics.removeValue(forKey: buffer)
        for p in panes where p.selected == buffer { p.selected = nil }
        if pane?.selected == buffer { pane?.selected = nil }
    }

    /// The app came back to the front: iOS has closed its connections meanwhile.
    func resumed() {
        for (id, b) in backends where !refused.contains(id) {
            switch b {
            case .irc(let n): if !n.isConnected() { n.connect() }
            case .lounge(let a): if !a.isConnected() { a.connect() }
            case .matrix(let a): if !a.isConnected() { a.connect() }
            }
        }
    }

    /// Where the app keeps its settings and Matrix stores: its own folder (on the Mac, without
    /// a sandbox, Application Support is the user's own).
    static var dataDir: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        #if os(macOS)
            let dir = base.appendingPathComponent(Bundle.main.bundleIdentifier ?? "io.github.sebastius.SloppyBalloon")
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            return dir
        #else
            return base
        #endif
    }

    static func matrixStore(_ id: String) -> URL {
        dataDir
            .appendingPathComponent("matrix").appendingPathComponent(id)
    }

    private func matrixConfig(_ cfg: [String: Any]) -> MatrixConfig {
        let s = { (k: String) in cfg[k] as? String ?? "" }
        let id = s("id")
        // the store's passphrase: made once, kept with the other secrets
        var passphrase = s("store_passphrase")
        if passphrase.isEmpty {
            passphrase = UUID().uuidString + UUID().uuidString
            let p = passphrase
            editConfig(id) { $0["store_passphrase"] = p }
        }
        return MatrixConfig(
            homeserver: s("homeserver"), name: s("name"), user: s("user"), password: s("password"),
            session: s("session"), storeDir: Self.matrixStore(id).path, storePassphrase: passphrase,
            deviceName: "Sloppy Balloon (\(AppState.deviceModel))")
    }

    private func ircConfig(_ cfg: [String: Any]) -> IrcConfig {
        let s = { (k: String) in cfg[k] as? String ?? "" }
        let opt = { (k: String) in s(k).isEmpty ? nil : s(k) }
        let tls = cfg["tls"] as? Bool ?? true
        var port = (cfg["port"] as? NSNumber)?.intValue ?? Int(s("port")) ?? 0
        if port <= 0 || port > 65535 { port = tls ? 6697 : 6667 }
        let conn = ConnConfig(
            host: s("host"), port: UInt16(port), tls: tls, verifyTls: cfg["verify_tls"] as? Bool ?? true,
            password: opt("password"), nick: opt("nick") ?? "balloon", altNick: opt("alt_nick"),
            username: opt("username"), realname: opt("realname"), saslUser: opt("sasl_user"),
            saslPassword: opt("sasl_password"), fallbackEncoding: opt("fallback_encoding"),
            pingAfterSecs: 60, lostAfterSecs: 240)
        return IrcConfig(
            conn: conn, name: opt("name"), autojoin: cfg["autojoin"] as? [String] ?? [],
            showMotd: bool("show_motd"), highlightWords: value("highlight_words") as? [String] ?? [],
            version: "Sloppy Balloon", ignore: cfg["ignore"] as? [String] ?? [])
    }

    // ------------------------------------------------------------ what the core tells

    private func onModel(_ e: ModelEvent) {
        switch e {
        case .networkAdded(let info):
            nets[info.id] = Net(info: info, configId: configOf(info.id) ?? "")
        case .networkRemoved(let network):
            dropNetwork(network)
        case .networkChanged(let info):
            nets[info.id]?.info = info
            if case .connected = info.status { nets[info.id]?.status = "" }
            for c in comics.values where c.network == info.id { cast.addSelfNick(nick: info.nick) }
        case .bufferAdded(let info):
            bufferAdded(info)
        case .bufferRemoved(let buffer):
            dropBuffer(buffer)
        case .bufferChanged(let info):
            bufs[info.id]?.info = info
            openAsked(info)
        case .lineAdded(let buffer, let line):
            lineAdded(buffer, line)
        case .lineChanged(let buffer, let line):
            if let i = lines[buffer]?.lastIndex(where: { $0.id == line.id }) { lines[buffer]?[i] = line }
            comics[buffer]?.changed(line)
        case .typing(let buffer, let nicks):
            typing[buffer] = nicks
        case .cleared(let buffer):
            lines[buffer] = []
            comics[buffer]?.clear()
        case .membersReset(let buffer, let list):
            members[buffer] = list
            comics[buffer]?.titleIfNew(self)
        case .memberChanged(let buffer, let member):
            var list = members[buffer] ?? []
            if let i = list.firstIndex(where: { $0.nick == member.nick }) { list[i] = member } else { list.append(member) }
            members[buffer] = list
        case .memberRemoved(let buffer, let nick):
            members[buffer]?.removeAll { $0.nick == nick }
        case .memberRenamed(let buffer, let old, let new):
            if let i = members[buffer]?.firstIndex(where: { $0.nick == old }) { members[buffer]?[i].nick = new }
        case .nickChanged(_, let old, let new, let own):
            if own { cast.addSelfNick(nick: new) } else { cast.rename(old: old, new: new) }
            for c in comics.values { c.comic.rename(old: old, new: new) }
        case .whois(_, let info):
            if whoisWanted.remove(info.nick.lowercased()) != nil { whois = info }
        case .bans(let buffer, let list):
            bans[buffer] = list
        case .channels(let network, let list):
            channels[network] = list
        case .wantOpen(let buffer):
            selected = buffer
        case .rewritten(let buffer):
            lines[buffer] = session.lines(buffer: buffer, count: UInt32(Self.maxLines))
            comics[buffer]?.replay(self)
        default:
            break
        }
    }

    private func configOf(_ network: UInt64) -> String? {
        for (id, b) in backends {
            switch b {
            case .irc(let n): if n.id() == network { return id }
            case .lounge(let a): if a.networks().contains(network) { return id }
            case .matrix(let a): if a.network() == network { return id }
            }
        }
        return nil
    }

    private func bufferAdded(_ info: BufferInfo) {
        bufs[info.id] = Buf(info: info, unread: info.unread, highlights: info.highlights)
        lines[info.id] = session.lines(buffer: info.id, count: UInt32(Self.maxLines))
        members[info.id] = session.members(buffer: info.id)
        if info.kind != .server {
            let c = ComicBuf(model: self, buffer: info.id, network: info.network)
            comics[info.id] = c
            c.replay(self)
        }
        if nets[info.network]?.configId.isEmpty == true, let id = configOf(info.network) {
            nets[info.network]?.configId = id
        }
        openAsked(info)
    }

    /// For screenshots in the simulator: -open "#channel" [-view text] opens it when it comes.
    private func openAsked(_ info: BufferInfo) {
        #if DEBUG
            // for screenshots in the simulator: -open "#channel" [-view text]
            // -open "network/#channel" when more networks have it
            guard let want = UserDefaults.standard.string(forKey: "open"), !want.isEmpty else { return }
            let (net, name) = want.contains("/")
                ? (String(want.prefix { $0 != "/" }), String(want.drop { $0 != "/" }.dropFirst()))
                : ("", want)
            // the network ("BalloonTest/#test") or the account ("Test Lounge/#test")
            let of = nets[info.network]?.info.name == net || configOf(info.network).flatMap { config($0)?["name"] as? String } == net
            if selected == nil, info.name == name || info.title == name, net.isEmpty || of {
                if let v = UserDefaults.standard.string(forKey: "view") { comicView[info.id] = v != "text" }
                selected = info.id
            }
        #endif
    }

    private func lineAdded(_ buffer: UInt64, _ line: Line) {
        var list = lines[buffer] ?? []
        // the buffer's lines were read when it came, and its LineAdded events may still have
        // been on their way: a line that is there already is not added again
        if let last = list.last, line.id <= last.id, list.contains(where: { $0.id == line.id }) { return }
        list.append(line)
        if list.count > Self.maxLines { list.removeFirst(list.count - Self.maxLines) }
        lines[buffer] = list
        comics[buffer]?.add(line, self)
        heard(buffer, line)
        if !isShown(buffer), !line.own, !line.history, isTalk(line), !hides(line, buffer) {
            bufs[buffer]?.unread += 1
            if line.highlight { bufs[buffer]?.highlights += 1 }
        }
    }

    func isTalk(_ line: Line) -> Bool {
        [.privmsg, .action, .notice].contains(line.kind)
    }

    private func onLounge(_ id: String, _ e: LoungeEvent) {
        let text: String
        var error = false
        #if DEBUG
            switch e {
            case .trace(let t): print("lounge \(id): \(t)")
            case .event(let name, _): if name == "init" { print("lounge \(id): init") }
            case .token(let t): print("lounge \(id): token \(t.isEmpty ? "forgotten" : "received")")
            default: print("lounge \(id): \(e)")
            }
        #endif
        switch e {
        case .token(let token):
            editConfig(id) { n in
                n["token"] = token
                if !token.isEmpty { n["password"] = "" }
            }
            return
        case .connecting: text = tr("Connecting to The Lounge…")
        case .loggingIn: text = tr("Logging in to The Lounge…")
        case .connected: text = ""
        case .badAddress(let url): (text, error) = (trf("Invalid address: {u}", ["u": url]), true)
        case .connectFailed(let message): (text, error) = (trf("Cannot reach The Lounge: {e}", ["e": message]), true)
        case .loginFailed:
            refused.insert(id)
            (text, error) = (tr("Login to The Lounge failed: check user name and password"), true)
        case .refused:
            refused.insert(id)
            (text, error) = (tr("The Lounge refused the connection"), true)
        case .signedOut:
            refused.insert(id)
            (text, error) = (tr("Signed out of The Lounge"), true)
        case .lost: (text, error) = (tr("Connection to The Lounge lost"), true)
        case .event(let name, _) where name == "init":
            text = ""
        default: return
        }
        accountStatus(id, text, error)
    }

    private func onMatrix(_ id: String, _ e: MatrixEvent) {
        switch e {
        case .session:
            // (kept already, see keepSession)
            settingsChanged += 1
            loginURL = nil
            accountStatus(id, "", false)
        case .loginFailed(let message):
            refused.insert(id)
            accountStatus(id, trf("Login failed: {e}", ["e": message]), true)
            if Self.ended(message) { endedSession = (id, tr("Your session has ended.")) }
        case .openUrl(let url):
            loginURL = URL(string: url)
        case .error(let message):
            accountStatus(id, message, true)
            // the session cannot be renewed (its token was used up): only signing in again helps
            if Self.ended(message) { endedSession = (id, message) }
        case .security(let recovery, let verified):
            security[id] = Security(recovery: recovery, verified: verified)
            // on a device without the keys (recovery set up elsewhere), ask once how to get them
            if recovery == "incomplete", !verified, askedKeys.insert(id).inserted { unlocking = id }
        case .invited(let buffer, let room, let inviter, let direct):
            if !AppState.active, bool(direct ? "notify_queries" : "notifications") {
                inviteNotification(buffer, room, inviter)
            }
        case .recoveryKey(let key):
            recoveryKey = key
        case .appears(_, let nick, let character):
            if let got = cast.setLook(nick: nick, name: character) {
                for c in comics.values { c.comic.relook(nick: nick, look: got) }
            }
        case .media(let buffer, let msgid, let preview, let data, _, _, _) where preview:
            gotMedia(Media.url(buffer, msgid), data.isEmpty ? nil : data)
        case .fileSent(_, let name, let error) where !error.isEmpty:
            alert = trf("Sending {name} failed: {e}", ["name": name, "e": error])
        case .ignored(let users):
            if matrixIgnored[id] != users {
                matrixIgnored[id] = users
                ignoringChanged(configId: id)
            }
        case .roomsFound(_, let rooms, let error):
            foundRooms = rooms
            roomsError = error
        case .verification(let flow, let user, let device, let state, let emojis, let reason):
            verification = Verification(
                flow: flow, configId: id, user: user, device: device, state: state, emojis: emojis,
                reason: reason)
        default:
            break
        }
    }

    private static func ended(_ message: String) -> Bool {
        message.localizedCaseInsensitiveContains("refresh token")
            || message.localizedCaseInsensitiveContains("session ended")
    }

    private func accountStatus(_ id: String, _ text: String, _ error: Bool) {
        accountState[id] = (text, error)
        for (k, n) in nets where n.configId == id {
            nets[k]?.status = text
            nets[k]?.error = error
        }
        if !error || text.isEmpty { return }
        if !nets.values.contains(where: { $0.configId == id }) {
            alert = "\(config(id)?["name"] as? String ?? ""): \(text)"
        }
    }

    // ------------------------------------------------------------ what the user does

    private func opened(_ buffer: UInt64) {
        clearNotifications(buffer)
        bufs[buffer]?.unread = 0
        bufs[buffer]?.highlights = 0
        if let id = nets[bufs[buffer]?.info.network ?? 0]?.configId {
            set("last_buffer", [id, bufs[buffer]?.info.name ?? ""])
        }
        switch backend(ofBuffer: buffer)?.1 {
        case .irc(let n): n.setActive(buffer: buffer)
        case .lounge(let a): a.open(buffer: buffer)
        case .matrix(let a): a.seen(buffer: buffer)
        case nil: break
        }
    }

    /// A line typed in buffer.
    func input(_ buffer: UInt64, _ text: String) {
        guard !text.isEmpty, let (_, b) = backend(ofBuffer: buffer) else { return }
        let result: Input
        switch b {
        case .irc(let n): result = n.input(buffer: buffer, text: text)
        case .lounge(let a): result = a.input(buffer: buffer, text: text)
        case .matrix(let a): result = a.input(buffer: buffer, text: text)
        }
        switch result {
        case .open(let buffer): selected = buffer
        case .whois(let nick): whoisWanted.insert(nick.lowercased())
        case .bans(let buffer):
            bans[buffer] = nil
            requestBans(buffer)
            showingBans = buffer
        case .close(let buffer): close(buffer)
        case .clear(let buffer):
            lines[buffer] = []
            comics[buffer]?.clear()
        case .ignore(let network, let masks):
            if let id = nets[network]?.configId {
                editConfig(id) { $0["ignore"] = masks }
                ignoringChanged(configId: id)
            }
        case .appear(_, let character):
            cast.setSelfLook(look: character)
            set("my_character", character)
            for c in comics.values { c.replay(self) }
        default: break
        }
    }

    func typed(_ buffer: UInt64, _ typing: Bool) {
        guard bool("send_typing"), case .matrix(let a) = backend(ofBuffer: buffer)?.1 else { return }
        a.typing(buffer: buffer, typing: typing)
    }

    func close(_ buffer: UInt64) {
        switch backend(ofBuffer: buffer)?.1 {
        case .irc(let n): n.close(buffer: buffer, reason: nil)
        case .lounge(let a): a.close(buffer: buffer)
        case .matrix: input(buffer, "/part")
        case nil: break
        }
    }

    /// Older messages, before the oldest shown (Matrix, The Lounge); they come as Rewritten.
    func more(_ buffer: UInt64) {
        switch backend(ofBuffer: buffer)?.1 {
        case .matrix(let a): a.more(buffer: buffer)
        case .lounge(let a): a.more(buffer: buffer)
        default: break
        }
    }

    /// Whether a buffer has older messages to load: a Matrix room, a Lounge channel.
    func hasHistory(_ buffer: UInt64) -> Bool {
        guard bufs[buffer]?.info.kind != .server else { return false }
        switch backend(ofBuffer: buffer)?.1 {
        case .matrix, .lounge: return true
        default: return false
        }
    }

    func matrix(_ configId: String) -> MatrixAccount? {
        if case .matrix(let a) = backends[configId] { return a }
        return nil
    }

    func matrixAccounts() -> [(String, String)] {
        backends.compactMap { id, b in
            if case .matrix = b { return (id, config(id)?["name"] as? String ?? id) }
            return nil
        }
    }

    /// The words of a line in a buffer; nil: not shown.
    func words(_ line: Line, _ buffer: UInt64) -> String? {
        if hides(line, buffer) { return nil }
        if [.join, .part, .quit, .nick].contains(line.kind), string("joins") == "hide" { return nil }
        if line.kind == .motd, !bool("show_motd") { return nil }
        return lineWords(line: line, bufferName: bufs[buffer]?.info.name ?? "", language: I18n.language)
    }

    // ------------------------------------------------------------ the comic

    func comic(_ buffer: UInt64) -> ComicBuf? { comics[buffer] }

    var allComics: [ComicBuf] { Array(comics.values) }

    /// Who is ignored changed: the comics of that account again, without them.
    func ignoringChanged(configId: String) {
        for c in comics.values where nets[c.network]?.configId == configId { c.replay(self) }
    }

    var comicRenderer: ComicRenderer { renderer(for: art.defaultBackground()) }

    /// What a comic panel looks like, besides its background: a panel is drawn again when it
    /// changes.
    func comicStyle(dark: Bool) -> String {
        "\(comicFont)|\(comicSize)|\(comicPaper.key)|\(dark)|\(bool("name_tags"))"
    }

    /// The renderer for a background and the comic's style, one each.
    func renderer(for background: String, dark: Bool = false) -> ComicRenderer {
        let key = "\(background)|\(comicStyle(dark: dark))"
        if let r = renderers[key] { return r }
        let r = ComicRenderer(
            art: art, font: comicFont, size: comicSize, theme: comicPaper.theme(dark: dark),
            background: background, nameTags: bool("name_tags"),
            words: ComicWords(
                starring: tr("Starring"), shares: tr("{nick} shares:"), loading: tr("Loading picture…"),
                noPicture: tr("No picture")))
        renderers[key] = r
        return r
    }

    var comicFont: String {
        let f = string("comic_font")
        return f.isEmpty ? "Comic Relief" : f
    }

    var comicSize: Double {
        let s = double("comic_font_size")
        return s > 0 ? s : 11
    }

    func myNick(_ network: UInt64) -> String { nets[network]?.info.nick ?? "" }

    /// The buffers in the order of the list: by network, the server window first.
    var orderedBuffers: [UInt64] {
        nets.values.sorted { $0.info.id < $1.info.id }.flatMap { n in
            bufs.values.filter { $0.info.network == n.id }.sorted { a, b in
                if (a.info.kind == .server) != (b.info.kind == .server) { return a.info.kind == .server }
                return a.name.lowercased() < b.name.lowercased()
            }.map(\.id)
        }
    }

    /// The next (1) or previous (-1) buffer of the list.
    func step(_ by: Int) {
        let all = orderedBuffers
        guard !all.isEmpty else { return }
        let i = selected.flatMap { all.firstIndex(of: $0) } ?? -by
        selected = all[(i + by + all.count) % all.count]
    }

    /// The n-th channel or conversation (⌘1 … ⌘9), server windows not counted.
    func pick(_ n: Int) {
        let talk = orderedBuffers.filter { bufs[$0]?.info.kind != .server }
        if n <= talk.count { selected = talk[n - 1] }
    }

    /// The user picks a character: drawn so from now on, kept in the Matrix profiles, and (when
    /// the setting says so) announced where the user is, so other Comic Chat programs draw it too.
    func pickCharacter(_ name: String) {
        cast.setSelfLook(look: name)
        set("my_character", name)
        for n in nets.values where !n.info.nick.isEmpty {
            if let got = cast.setLook(nick: n.info.nick, name: name) {
                for c in comics.values { c.comic.relook(nick: n.info.nick, look: got) }
            }
        }
        for b in backends.values { if case .matrix(let a) = b { a.setCharacter(character: name) } }
        if bool("announce_character"), let b = selected, bufs[b]?.info.kind != .server,
            let n = bufs[b]?.info.network, nets[n]?.info.status == .connected
        {
            input(b, "# Appears as \(name.uppercased()).")
        }
    }
}

// ---------------------------------------------------------------- listeners

/// The core's listeners call on their own threads: to the main queue, in order.
final class ToMain: ModelListener, @unchecked Sendable {
    let f: @MainActor (ModelEvent) -> Void
    init(_ f: @escaping @MainActor (ModelEvent) -> Void) { self.f = f }
    func onModel(event: ModelEvent) { DispatchQueue.main.async { self.f(event) } }
}

final class LoungeToMain: LoungeListener, @unchecked Sendable {
    let f: @MainActor (LoungeEvent) -> Void
    init(_ f: @escaping @MainActor (LoungeEvent) -> Void) { self.f = f }
    func onEvent(event: LoungeEvent) { DispatchQueue.main.async { self.f(event) } }
}

final class MatrixToMain: MatrixListener, @unchecked Sendable {
    let keep: (String) -> Void
    let f: @MainActor (MatrixEvent) -> Void
    /// keep: the session, kept before the event goes to the main thread
    init(keep: @escaping (String) -> Void, _ f: @escaping @MainActor (MatrixEvent) -> Void) {
        self.keep = keep
        self.f = f
    }
    func onEvent(event: MatrixEvent) {
        if case .session(let s, _) = event { keep(s) }
        DispatchQueue.main.async { self.f(event) }
    }
}

/// A window: the buffer it shows. Picking one in a window makes it the window used last.
@MainActor @Observable final class Pane {
    @ObservationIgnored weak var model: AppModel?
    var selected: UInt64? {
        didSet {
            model?.pane = self
            if let b = selected { model?.shown(b) }
        }
    }

    init(model: AppModel?) { self.model = model }
}
