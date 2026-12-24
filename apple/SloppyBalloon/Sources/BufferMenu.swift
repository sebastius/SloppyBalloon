// What a buffer's menu has, as in the Linux app: the comic's background, the comic as a
// picture, the topic, the ban list, muting; and the windows that answer a question to the
// server: WHOIS, the ban list and the network's channel list.
import BalloonCore
import SwiftUI
import UniformTypeIdentifiers

extension AppModel {
    /// "network/buffer" in lower case: how the settings name a buffer.
    func key(_ buffer: UInt64) -> String {
        guard let b = bufs[buffer] else { return "" }
        return "\(nets[b.info.network]?.info.name ?? "")/\(b.info.name)".lowercased()
    }

    func perBuffer(_ setting: String, _ buffer: UInt64) -> String? {
        (value(setting) as? [String: Any])?[key(buffer)] as? String
    }

    func setPerBuffer(_ setting: String, _ buffer: UInt64, _ v: String) {
        var m = value(setting) as? [String: Any] ?? [:]
        m[key(buffer)] = v
        set(setting, m)
    }

    /// Muted: new messages give no count and no bold name; mentions still do.
    func isMuted(_ buffer: UInt64) -> Bool {
        if let m = bufs[buffer]?.info.muted { return m }
        return (value("muted") as? [String] ?? []).contains(key(buffer))
    }

    func setMuted(_ buffer: UInt64, _ on: Bool) {
        let k = key(buffer)
        set("muted", (value("muted") as? [String] ?? []).filter { $0 != k } + (on ? [k] : []))
        if bufs[buffer]?.info.muted != nil { bufs[buffer]?.info.muted = on }
        if on { bufs[buffer]?.unread = 0 }
        if case .lounge(let a) = backend(ofBuffer: buffer)?.1 { a.setMuted(buffer: buffer, muted: on) }
    }

    /// The comic's background in a buffer.
    func background(_ buffer: UInt64) -> String {
        let all = art.backgrounds()
        let def = string("default_background")
        let name = perBuffer("backgrounds", buffer) ?? (def.isEmpty ? art.defaultBackground() : def)
        return all.contains(name) ? name : art.defaultBackground()
    }

    func setBackground(_ buffer: UInt64, _ name: String) {
        setPerBuffer("backgrounds", buffer, name)
        comic(buffer)?.restyled += 1
    }

    /// Whether the buffer shows its comic (else its text).
    func showsComic(_ buffer: UInt64) -> Bool {
        guard bufs[buffer]?.info.kind != .server, comic(buffer) != nil else { return false }
        if let v = comicView[buffer] { return v }
        return (perBuffer("views", buffer) ?? string("default_view")) != "text"
    }

    func setShowsComic(_ buffer: UInt64, _ on: Bool) {
        comicView[buffer] = on
        setPerBuffer("views", buffer, on ? "comic" : "text")
    }

    func requestBans(_ buffer: UInt64) {
        switch backend(ofBuffer: buffer)?.1 {
        case .irc(let n): n.requestBans(buffer: buffer)
        case .lounge(let a): a.requestBans(buffer: buffer)
        default: break
        }
    }

    func whois(_ buffer: UInt64, _ nick: String) {
        whoisWanted.insert(nick.lowercased())
        input(buffer, "/whois \(nick)")
    }

    func requestChannels(_ network: UInt64) {
        channels[network] = nil
        if case .irc(let n) = backend(ofNetwork: network)?.1 { n.requestChannels() }
    }

    func canListChannels(_ network: UInt64) -> Bool {
        if case .irc = backend(ofNetwork: network)?.1 { return true }
        return false
    }

    /// The panels of the comic on the screen now, in rows as there, as a picture to share.
    func comicPicture(_ buffer: UInt64) -> PlatformImage? {
        guard let whole = comic(buffer) else { return nil }
        let panels = whole.panels.filter { whole.onScreen.contains($0.seq) }
        guard !panels.isEmpty else { return nil }
        let cols = max(1, min(whole.columns, panels.count))
        let side = 600, gap = 24
        let dark = string("comic_dark") == "dark"
        let r = renderer(for: background(buffer), dark: dark)
        let rows = (panels.count + cols - 1) / cols
        let size = CGSize(width: cols * side + (cols + 1) * gap, height: rows * side + (rows + 1) * gap)
        let (w, h) = (Int(size.width), Int(size.height))
        let made = Pictures.draw(w, h) { ctx in
            ctx.setFillColor(PlatformColor(comicPaper.page(dark: dark)).cgColor)
            ctx.fill(CGRect(origin: .zero, size: size))
            for (i, p) in panels.enumerated() {
                let picture = p.kind == "image" ? previews[p.url]?.picture : nil
                guard let d = r.panel(panel: p, width: UInt32(side), height: UInt32(side), picture: picture, loading: false),
                    let img = cgImage(d)
                else { continue }
                let x = gap + (i % cols) * (side + gap), y = gap + (i / cols) * (side + gap)
                // Core Graphics counts from the bottom
                ctx.draw(img, in: CGRect(x: x, y: h - y - side, width: side, height: side))
            }
        }
        return made.map { PlatformImage.of($0) }
    }
}

/// The ⋯ menu of a buffer.
struct BufferMenu: View {
    @Environment(AppModel.self) private var model
    let buffer: UInt64
    @Binding var searching: Bool
    @Binding var sharing: SharedPicture?
    @Binding var editingTopic: Bool
    @Binding var showingBans: Bool

    var body: some View {
        let kind = model.bufs[buffer]?.info.kind
        Menu {
            Button(tr("Search…"), systemImage: "magnifyingglass") { searching = true }
            if kind != .server, model.comic(buffer) != nil {
                Section {
                    if model.showsComic(buffer) {
                        Button(tr("Save These Panels as a Picture…"), systemImage: "square.and.arrow.up") {
                            if let img = model.comicPicture(buffer) {
                                sharing = SharedPicture(image: img, name: model.bufs[buffer]?.name ?? "comic")
                            }
                        }
                    }
                    Picker(selection: Binding(get: { model.background(buffer) }, set: { model.setBackground(buffer, $0) })) {
                        ForEach(model.art.backgrounds(), id: \.self) { Text($0.capitalized).tag($0) }
                    } label: {
                        Label(tr("Background"), systemImage: "photo.artframe")
                    }
                    .pickerStyle(.menu)
                }
            }
            if kind == .channel {
                Section {
                    Button(tr("Change topic…"), systemImage: "text.bubble") { editingTopic = true }
                    if model.canListIgnored(model.bufs[buffer]?.info.network ?? 0) || isLounge {
                        Button(tr("Bans…"), systemImage: "hand.raised") {
                            model.requestBans(buffer)
                            showingBans = true
                        }
                    }
                }
            }
            if kind != .server {
                let muted = model.isMuted(buffer)
                Button(muted ? tr("Unmute") : tr("Mute"), systemImage: muted ? "bell" : "bell.slash") {
                    model.setMuted(buffer, !muted)
                }
                Section {
                    Button(tr("Clear"), systemImage: "eraser") { model.input(buffer, "/clear") }
                    Button(kind == .channel ? tr("Leave") : tr("Close"), systemImage: "xmark", role: .destructive) {
                        model.close(buffer)
                    }
                }
            }
            Section {
                Button(tr("Settings"), systemImage: "gear") { model.showingSettings = true }
            }
        } label: {
            Image(systemName: "ellipsis")
        }
        .plainMenu()
        .accessibilityLabel(tr("More"))
    }

    private var isLounge: Bool {
        if case .lounge = model.backend(ofBuffer: buffer)?.1 { return true }
        return false
    }
}

struct SharedPicture: Identifiable {
    let id = UUID()
    let image: PlatformImage
    let name: String
}

#if os(macOS)
    /// On the Mac: the picture, to share or save.
    struct ShareSheet: View {
        @Environment(\.dismiss) private var dismiss
        let items: [Any]
        @State private var saving = false

        var body: some View {
            let img = items.first as? NSImage
            VStack(spacing: 16) {
                if let img { Image(nsImage: img).resizable().scaledToFit().frame(maxWidth: 520, maxHeight: 420) }
                HStack {
                    Button(tr("Cancel")) { dismiss() }.keyboardShortcut(.cancelAction)
                    Spacer()
                    if let img, let cg = img.cg {
                        ShareLink(item: Image(nsImage: img), preview: SharePreview(tr("Comic"), image: Image(nsImage: img)))
                        Button(tr("Save…")) { saving = true }
                            .keyboardShortcut(.defaultAction)
                            .fileExporter(isPresented: $saving, document: PNGFile(image: cg), contentType: .png, defaultFilename: "comic.png") { _ in dismiss() }
                    }
                }
            }
            .padding(20)
        }
    }

    struct PNGFile: FileDocument {
        static var readableContentTypes: [UTType] { [.png] }
        let image: CGImage
        init(image: CGImage) { self.image = image }
        init(configuration: ReadConfiguration) throws { throw CocoaError(.fileReadUnsupportedScheme) }
        func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
            FileWrapper(regularFileWithContents: Pictures.data(image, .png) ?? Data())
        }
    }
#else
    /// The share sheet, for a picture (it can also be saved to Photos or Files from there).
    struct ShareSheet: UIViewControllerRepresentable {
        let items: [Any]
        func makeUIViewController(context: Context) -> UIActivityViewController {
            UIActivityViewController(activityItems: items, applicationActivities: nil)
        }
        func updateUIViewController(_ vc: UIActivityViewController, context: Context) {}
    }
#endif

struct BansView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let buffer: UInt64

    var body: some View {
        NavigationStack {
            List {
                if let bans = model.bans[buffer] {
                    if bans.isEmpty { Text(tr("Nobody is banned")).foregroundStyle(.secondary) }
                    ForEach(bans, id: \.mask) { b in
                        VStack(alignment: .leading) {
                            Text(b.mask).monospaced()
                            if !b.setBy.isEmpty {
                                Text(trf("set by {nick}", ["nick": b.setBy])).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        .swipeActions {
                            Button(tr("Remove")) { model.input(buffer, "/mode -b \(b.mask)") ; model.requestBans(buffer) }.tint(.red)
                        }
                    }
                } else {
                    ProgressView()
                }
            }
            .navigationTitle(trf("Bans in {channel}", ["channel": model.bufs[buffer]?.name ?? ""]))
            .inlineTitle()
            .toolbar { Button(tr("Done")) { dismiss() } }
        }
    }
}

struct WhoisView: View {
    @Environment(\.dismiss) private var dismiss
    let info: WhoisInfo

    var body: some View {
        NavigationStack {
            Form {
                if info.error {
                    Text(trf("There is nobody called {nick}", ["nick": info.nick]))
                } else {
                    row(tr("User"), [info.ident, info.hostname].compactMap { $0 }.joined(separator: "@"))
                    row(tr("Real name"), info.realName)
                    row(tr("Account"), info.account)
                    row(tr("Channels"), info.channels)
                    row(tr("Server"), [info.server, info.serverInfo].compactMap { $0 }.joined(separator: " — "))
                    row(tr("Away"), info.away)
                    if let idle = info.idle {
                        row(tr("Idle"), Duration.seconds(idle).formatted(.units(allowed: [.days, .hours, .minutes, .seconds], width: .abbreviated)))
                    }
                    if let logon = info.logon {
                        row(tr("Online since"), Date(timeIntervalSince1970: TimeInterval(logon)).formatted(date: .abbreviated, time: .shortened))
                    }
                    if info.secure { Label(tr("Uses a secure connection"), systemImage: "lock") }
                    row(tr("Operator"), info.operator)
                }
            }
            .appForm()
            .navigationTitle(info.nick)
            .inlineTitle()
            .toolbar { Button(tr("Done")) { dismiss() } }
        }
        .presentationDetents([.medium, .large])
    }

    @ViewBuilder
    private func row(_ label: String, _ value: String?) -> some View {
        if let value, !value.isEmpty { LabeledContent(label, value: value) }
    }
}

/// A network's channels (LIST), to search and join.
struct ChannelList: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let network: UInt64
    @State private var search = ""

    var body: some View {
        NavigationStack {
            let all = model.channels[network]
            List {
                if let all {
                    let q = search.lowercased()
                    ForEach(all.filter { q.isEmpty || $0.name.lowercased().contains(q) || $0.topic.lowercased().contains(q) }.prefix(500), id: \.name) { c in
                        Button {
                            if let server = model.nets[network]?.info.server { model.input(server, "/join \(c.name)") }
                            dismiss()
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                HStack {
                                    Text(c.name).font(.headline)
                                    Spacer()
                                    Text(trf("{n} people", ["n": "\(c.users)"])).font(.caption).foregroundStyle(.secondary)
                                }
                                if !c.topic.isEmpty { Text(strip(text: c.topic)).font(.caption).lineLimit(2).foregroundStyle(.secondary) }
                            }
                        }
                        .buttonStyle(.plain)
                    }
                } else {
                    HStack { ProgressView(); Text(tr("Asking the server for its channels…")) }
                }
            }
            .searchable(text: $search, prompt: tr("Channel name or topic"))
            .navigationTitle(trf("Channels on {name}", ["name": model.nets[network]?.info.name ?? ""]))
            .inlineTitle()
            .toolbar { Button(tr("Done")) { dismiss() } }
        }
        .onAppear { model.requestChannels(network) }
    }
}
