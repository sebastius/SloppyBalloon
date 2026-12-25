// The settings, the Matrix keys of each account, finding rooms and verifying devices.
import BalloonCore
import SwiftUI

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    #if os(macOS)
        @State private var part = Part.general
    #endif

    var body: some View {
        #if os(macOS)
            // the Mac's settings window, as System Settings has it: the parts in a sidebar
            NavigationSplitView {
                List(Part.allCases, selection: $part) { p in
                    Label(p.title, systemImage: p.icon).tag(p)
                }
                .navigationSplitViewColumnWidth(190)
                .toolbar(removing: .sidebarToggle)
            } detail: {
                NavigationStack {
                    Form { content(part) }
                        .appForm()
                        .navigationTitle(part.title)
                }
                .id(part)
            }
            #if DEBUG
                .onAppear {
                    let want = UserDefaults.standard.string(forKey: "settings")
                    if let p = Part.allCases.first(where: { "\($0)" == want }) { part = p }
                }
            #endif
            .frame(minWidth: 780, idealWidth: 820, minHeight: 540, idealHeight: 640)
        #else
            NavigationStack {
                Form {
                    general
                    text
                    comic
                    notifications
                    previews
                    files
                    privacy
                    accounts
                    about
                }
                .appForm()
                .navigationTitle(tr("Settings"))
                .inlineTitle()
                .toolbar { Button(tr("Done")) { dismiss() } }
            }
        #endif
    }

    #if os(macOS)
        enum Part: CaseIterable, Identifiable {
            case general, text, comic, notifications, files, accounts, about
            var id: Self { self }

            var title: String {
                switch self {
                case .general: tr("General")
                case .text: tr("Text")
                case .comic: tr("Comic")
                case .notifications: tr("Notifications")
                case .files: tr("Files")
                case .accounts: tr("Accounts")
                case .about: tr("About")
                }
            }

            var icon: String {
                switch self {
                case .general: "gearshape"
                case .text: "textformat"
                case .comic: "photo.artframe"
                case .notifications: "bell"
                case .files: "paperclip"
                case .accounts: "person.crop.circle"
                case .about: "info.circle"
                }
            }
        }

        @ViewBuilder private func content(_ part: Part) -> some View {
            switch part {
            case .general: general; privacy
            case .text: text
            case .comic: comic
            case .notifications: notifications
            case .files: previews; files
            case .accounts: accounts
            case .about: about
            }
        }
    #endif

    /// Appearance, language, what a channel shows.
    @ViewBuilder private var general: some View {
        Section(tr("Appearance")) {
            picker("color_scheme", tr("Colour scheme"), [("system", tr("Follow the system")), ("light", tr("Light")), ("dark", tr("Dark"))])
            picker("language", tr("Language"), [("auto", tr("System"))] + languages().map { ($0, languageName($0)) })
            picker("default_view", tr("Show channels as"), [("comic", tr("Comic")), ("text", tr("Text"))])
            picker("joins", tr("Joins and parts"), [("show", tr("Show")), ("compact", tr("Compact")), ("hide", tr("Hide"))])
            toggle("show_motd", tr("Show the message of the day"))
            toggle("nick_colors", tr("Coloured nicknames"))
            toggle("mirc_colors", tr("mIRC colours"))
        }
    }

    /// The text view: font, layout, times.
    @ViewBuilder private var text: some View {
        Section(tr("Text")) {
            picker("apple_text_font", tr("Font"), TextFont.kinds.map { ($0.0, tr($0.1)) })
            Picker(tr("Text size"), selection: Binding(get: { model.double("apple_text_size") }, set: { model.set("apple_text_size", $0) })) {
                ForEach(TextFont.sizes, id: \.self) { size in
                    Text(size == 0 ? tr("System") : "\(Int(size)) pt").tag(size)
                }
            }
            Picker(tr("Line spacing"), selection: Binding(get: { model.double("apple_line_spacing") }, set: { model.set("apple_line_spacing", $0) })) {
                ForEach(TextFont.spacings, id: \.self) { sp in
                    Text(sp == 0 ? tr("Tight") : "\(Int(sp)) pt").tag(sp)
                }
            }
            picker("apple_text_alignment", tr("Alignment"), [
                ("leading", tr("Left")), ("justified", tr("Justified")), ("center", tr("Centred")), ("trailing", tr("Right")),
            ])
            picker("apple_text_align", tr("Nicks"), [("inline", tr("Before the words")), ("column", tr("In a column"))])
            Toggle(tr("Brackets around nicks"), isOn: Binding(
                get: { model.value("apple_nick_brackets") as? Bool ?? true }, set: { model.set("apple_nick_brackets", $0) }))
            toggle("show_timestamps", tr("Show times"))
            if model.bool("show_timestamps") {
                picker("apple_time_place", tr("Times"), [("column", tr("In a column")), ("inline", tr("In the line"))])
                toggle("apple_time_seconds", tr("With seconds"))
            }
            VStack(alignment: .leading, spacing: 2 + model.textLayout.spacing) {
                LineRow(
                    line: Line.sample, words: tr("The quick brown fox jumps over the lazy dog"),
                    timestamps: model.bool("show_timestamps"), formatting: false, nickColors: model.bool("nick_colors"), layout: model.textLayout)
                LineRow(
                    line: Line.sample2, words: tr("Pack my box with five dozen liquor jugs, and then some more of them."),
                    timestamps: model.bool("show_timestamps"), formatting: false, nickColors: model.bool("nick_colors"), layout: model.textLayout)
            }
        }
    }

    /// The comic.
    @ViewBuilder private var comic: some View {
        Section(tr("Comic")) {
            NavigationLink {
                CharacterPicker()
            } label: {
                LabeledContent(tr("My character"), value: model.string("my_character").capitalized)
            }
            Stepper(
                trf("Panels per row: {n}", ["n": "\(Int(model.double("comic_panels_per_row")))"]),
                value: Binding(get: { model.double("comic_panels_per_row") }, set: { model.set("comic_panels_per_row", Int($0)) }),
                in: 1...6)
            picker("comic_theme", tr("Paper"), ComicPaper.all.map { ($0.key, tr($0.name)) })
            picker("comic_dark", tr("Dark comic"), [("system", tr("Follow the system")), ("dark", tr("Always")), ("light", tr("Never"))])
            Stepper(
                trf("Lettering size: {n}", ["n": String(format: "%.1f", model.comicSize)]),
                value: Binding(get: { model.comicSize }, set: { model.set("comic_font_size", $0) }),
                in: 8...16, step: 0.5)
            picker("default_background", tr("Default background"),
                   model.art.backgrounds().map { ($0, $0.capitalized) })
            toggle("name_tags", tr("Name tags"))
            toggle("announce_character", tr("Announce your character"))
            toggle("extra_rules", tr("Extra mood rules"))
        }
    }

    /// Mentions and notifications.
    @ViewBuilder private var notifications: some View {
        Section {
            toggle("notifications", tr("Notify when someone mentions you"))
            toggle("notify_queries", tr("Notify on private messages"))
            HighlightWords()
        } header: {
            Text(tr("Notifications"))
        }
    }

    /// Pictures and link previews (off: fetching a link tells its site).
    @ViewBuilder private var previews: some View {
        Section {
            Toggle(tr("Show pictures"), isOn: Binding(get: { model.bool("image_previews") }, set: {
                model.set("image_previews", $0)
                model.previewsChanged()
            }))
            Toggle(tr("Show link previews"), isOn: Binding(get: { model.bool("link_previews") }, set: {
                model.set("link_previews", $0)
                model.previewsChanged()
            }))
        } header: {
            Text(tr("Previews"))
        } footer: {
            Text(tr("To show a preview, Sloppy Balloon fetches the link. That tells the site that you saw it, so previews are off unless you turn them on."))
        }
    }

    /// Where files go.
    @ViewBuilder private var files: some View {
        Section {
            picker("upload_host", tr("File host"), [("catbox", "catbox.moe"), ("litterbox", tr("Litterbox (temporary)"))])
            if model.string("upload_host") == "litterbox" {
                picker("litterbox_time", tr("Litterbox keeps files for"),
                       ["1h", "12h", "24h", "72h"].map { ($0, "\($0.dropLast()) " + tr("hours")) })
            }
        } header: {
            Text(tr("Sending files"))
        } footer: {
            Text(tr("Networks of The Lounge use its own uploader when the server allows it; other IRC networks use this file host. Anyone with the link can open the file. Matrix sends files through your own server."))
        }
    }

    /// What others see of you.
    @ViewBuilder private var privacy: some View {
        Section(tr("Privacy")) {
            toggle("send_typing", tr("Let others see when I am typing"))
        }
    }

    /// Per account: who is ignored, the Matrix keys.
    @ViewBuilder private var accounts: some View {
        let lists = model.nets.values.filter { $0.info.server != 0 || model.canListIgnored($0.id) }.sorted { $0.id < $1.id }
        if !lists.isEmpty {
            Section(tr("Ignored people")) {
                ForEach(lists) { n in
                    NavigationLink {
                        IgnoredList(network: n.id)
                    } label: {
                        LabeledContent(n.info.name, value: "\(model.ignoredList(n.id).count)")
                    }
                }
            }
        }
        ForEach(model.matrixAccounts(), id: \.0) { id, name in
            MatrixKeys(configId: id, name: name)
        }
        if lists.isEmpty, model.matrixAccounts().isEmpty {
            Text(tr("No networks yet.")).foregroundStyle(.secondary)
        }
    }

    /// Versions and where the art comes from.
    @ViewBuilder private var about: some View {
        Section(tr("About")) {
            LabeledContent(tr("Version"), value: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "")
            LabeledContent(tr("Core"), value: coreVersion())
            Link(tr("Website"), destination: URL(string: "https://sebastius.github.io/SloppyBalloon/")!)
            NavigationLink(tr("Licences")) { LicencesView() }
            Text(tr("The characters come from Microsoft Comic Chat, released by Microsoft under the MIT licence. Sloppy Balloon is not made by Microsoft."))
                .font(.footnote).foregroundStyle(.secondary)
        }
    }

    private func languageName(_ code: String) -> String {
        Locale(identifier: code).localizedString(forLanguageCode: code)?.capitalized ?? code
    }

    private func toggle(_ key: String, _ label: String) -> some View {
        Toggle(label, isOn: Binding(get: { model.bool(key) }, set: { model.set(key, $0) }))
    }

    private func picker(_ key: String, _ label: String, _ options: [(String, String)]) -> some View {
        // not set yet: the first choice, which is the default
        Picker(label, selection: Binding(get: { model.string(key).isEmpty ? options.first?.0 ?? "" : model.string(key) }, set: { new in
            model.set(key, new)
            if key == "language" { I18n.set(new) }
        })) {
            ForEach(options, id: \.0) { Text($0.1).tag($0.0) }
        }
    }
}

struct CharacterPicker: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.displayScale) private var scale

    var body: some View {
        ScrollView {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 96), spacing: 12)], spacing: 12) {
                ForEach(model.art.names(), id: \.self) { name in
                    Button {
                        model.pickCharacter(name)
                        dismiss()
                    } label: {
                        VStack {
                            Portrait(look: name, side: 88)
                            Text(name.capitalized).font(.caption)
                        }
                        .padding(4)
                        .background(
                            RoundedRectangle(cornerRadius: 10)
                                .stroke(model.string("my_character") == name ? Color.accentColor : .clear, lineWidth: 3))
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding()
        }
        .navigationTitle(tr("My character"))
    }
}

struct Portrait: View {
    @Environment(AppModel.self) private var model
    @Environment(\.displayScale) private var scale
    let look: String
    let side: CGFloat
    @State private var image: CGImage?

    var body: some View {
        Group {
            if let image { Image(decorative: image, scale: scale).resizable() } else { Color.white }
        }
        .frame(width: side, height: side)
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .task(id: look) {
            let k = Double(scale)
            let px = UInt32((side * scale).rounded())
            let r = model.comicRenderer
            let d = await Task.detached { r.portrait(look: look, width: px, height: px, scale: k) }.value
            if let d { image = cgImage(d) }
        }
    }
}

/// A Matrix account's keys: recovery, and whether this device is verified.
struct MatrixKeys: View {
    @Environment(AppModel.self) private var model
    let configId: String
    let name: String
    @State private var key = ""
    @State private var askingKey = false

    var body: some View {
        let s = model.security[configId] ?? Security()
        Section {
            LabeledContent(tr("Recovery"), value: recoveryWords(s.recovery))
            LabeledContent(tr("This device"), value: s.verified ? tr("Verified") : tr("Not verified"))
            if s.recovery == "incomplete" {
                Button(tr("Enter Recovery Key…")) { askingKey = true }
            }
            if s.recovery == "disabled" {
                Button(tr("Set Up Recovery")) { model.matrix(configId)?.enableRecovery() }
            }
            if !s.verified {
                Button(tr("Verify with Another Device")) { model.matrix(configId)?.verifySelf() }
            }
        } header: {
            Text(trf("Keys of {name}", ["name": name]))
        }
        .alert(tr("Recovery key"), isPresented: $askingKey) {
            TextField(tr("Recovery key"), text: $key).plainTyping()
            Button(tr("Unlock")) {
                model.matrix(configId)?.recover(key: key)
                key = ""
            }
            Button(tr("Cancel"), role: .cancel) { key = "" }
        } message: {
            Text(tr("The key you wrote down when you set up recovery. It unlocks your encrypted messages on this device."))
        }
    }

    private func recoveryWords(_ r: String) -> String {
        switch r {
        case "enabled": return tr("Set up")
        case "disabled": return tr("Not set up")
        case "incomplete": return tr("Key needed")
        default: return tr("Unknown")
        }
    }
}

struct VerificationView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let verification: Verification

    var body: some View {
        let a = model.matrix(verification.configId)
        NavigationStack {
            VStack(spacing: 20) {
                switch verification.state {
                case "requested":
                    Text(trf("{device} wants to verify this device.", ["device": verification.device]))
                    Button(tr("Accept")) { a?.verifyAccept(flow: verification.flow) }.buttonStyle(.borderedProminent)
                case "emojis":
                    Text(tr("Do these emoji appear on the other device, in the same order?"))
                    Text(verification.emojis.joined(separator: "  ")).font(.system(size: 40))
                    HStack {
                        Button(tr("They Differ"), role: .destructive) { a?.verifyMismatch(flow: verification.flow) }
                        Button(tr("They Match")) { a?.verifyConfirm(flow: verification.flow) }.buttonStyle(.borderedProminent)
                    }
                case "done":
                    Label(tr("This device is verified."), systemImage: "checkmark.seal.fill").foregroundStyle(.green)
                case "cancelled":
                    Text(trf("Verification stopped: {reason}", ["reason": verification.reason]))
                default:
                    ProgressView()
                    Text(tr("Waiting for the other device…"))
                }
            }
            .multilineTextAlignment(.center)
            .padding()
            .navigationTitle(tr("Verify"))
            .inlineTitle()
            .toolbar {
                Button(["done", "cancelled"].contains(verification.state) ? tr("Done") : tr("Cancel")) {
                    if !["done", "cancelled"].contains(verification.state) { a?.verifyCancel(flow: verification.flow) }
                    model.verification = nil
                    dismiss()
                }
            }
        }
        .presentationDetents([.medium])
    }
}

/// A server's room directory, to join a room; or a new room.
struct FindRoom: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let configId: String
    @State private var search = ""
    @State private var creating = false
    @State private var newName = ""

    var body: some View {
        NavigationStack {
            List {
                if !model.roomsError.isEmpty {
                    Text(model.roomsError).foregroundStyle(.red)
                }
                ForEach(model.foundRooms, id: \.address) { r in
                    Button {
                        model.matrix(configId)?.joinRoom(address: r.address)
                        dismiss()
                    } label: {
                        VStack(alignment: .leading) {
                            Text(r.name.isEmpty ? r.address : r.name).font(.headline)
                            if !r.topic.isEmpty { Text(r.topic).font(.caption).lineLimit(2).foregroundStyle(.secondary) }
                            Text(trf("{n} people", ["n": "\(r.members)"])).font(.caption2).foregroundStyle(.tertiary)
                        }
                    }
                    .buttonStyle(.plain)
                }
            }
            .searchable(text: $search, prompt: tr("Room name or address"))
            .onSubmit(of: .search) {
                if search.hasPrefix("#") || search.hasPrefix("!") {
                    model.matrix(configId)?.joinRoom(address: search)
                    dismiss()
                } else {
                    model.matrix(configId)?.findRooms(search: search, server: "")
                }
            }
            .onAppear {
                model.foundRooms = []
                model.roomsError = ""
                model.matrix(configId)?.findRooms(search: "", server: "")
            }
            .navigationTitle(tr("Find a Room"))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Cancel")) { dismiss() } }
                ToolbarItem(placement: .primaryAction) { Button(tr("New Room…")) { creating = true } }
            }
            .alert(tr("New Room"), isPresented: $creating) {
                TextField(tr("Name"), text: $newName)
                Button(tr("Create")) {
                    model.matrix(configId)?.createRoom(name: newName, topic: "", public: false, encrypted: true)
                    dismiss()
                }
                Button(tr("Cancel"), role: .cancel) {}
            } message: {
                Text(tr("A private, encrypted room. Invite people with /invite."))
            }
        }
    }
}

/// Words that count as mentioning you, besides your nick.
struct HighlightWords: View {
    @Environment(AppModel.self) private var model
    @State private var text = ""

    var body: some View {
        TextField(tr("Extra highlight words (comma separated)"), text: $text)
            .plainTyping()
            .onAppear { text = (model.value("highlight_words") as? [String] ?? []).joined(separator: ", ") }
            .onSubmit {
                let words = text.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
                model.set("highlight_words", words)
                model.highlightWordsChanged()
            }
    }
}
