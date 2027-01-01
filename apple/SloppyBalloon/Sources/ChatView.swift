// A buffer: its lines as text or as a comic, who is typing, and the line to type in.
import BalloonCore
import SwiftUI

struct ChatView: View {
    @Environment(AppModel.self) private var model
    let buffer: UInt64
    @State private var text = ""
    @State private var replyTo: Line?
    @State private var editingLine: Line?
    @State private var showingMembers = false
    @State private var reporting: Line?
    @State private var picked: Picked?
    @State private var searching = false
    @State private var query = ""
    @State private var sharing: SharedPicture?
    @State private var editingTopic = false
    @State private var showingBans = false
    @FocusState private var typing: Bool
    @FocusState private var findFocus: Bool

    var body: some View {
        let buf = model.bufs[buffer]
        VStack(spacing: 0) {
            if let topic = buf?.info.topic, !topic.isEmpty {
                Text(strip(text: topic))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal)
                    .padding(.vertical, 6)
                    .contentShape(Rectangle())
                    // a long press: change it
                    .onLongPressGesture {
                        guard buf?.info.kind == .channel else { return }
                        Feedback.tap()
                        editingTopic = true
                    }
                    .accessibilityAction(named: tr("Change topic…")) { editingTopic = true }
                Divider()
            }
            if buf?.info.group == "invites", case .matrix(let a) = model.backend(ofBuffer: buffer)?.1 {
                VStack(spacing: 8) {
                    Text(tr("You are invited to this room.")).font(.subheadline)
                    HStack {
                        Button(tr("Decline"), role: .destructive) { model.close(buffer) }
                        Button(tr("Join")) { a.acceptInvite(buffer: buffer) }.buttonStyle(.borderedProminent)
                    }
                }
                .frame(maxWidth: .infinity)
                .padding()
                .modifier(Glass(shape: RoundedRectangle(cornerRadius: 24, style: .continuous)))
                .padding(.horizontal)
                .padding(.vertical, 6)
            }
            if searching {
                // a capsule of glass, as the system's own search fields
                HStack {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField(tr("Search"), text: $query)
                        .plainTyping()
                        .focused($findFocus)
                        .onAppear { findFocus = true }
                    if !query.isEmpty {
                        Button { query = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary) }
                            .accessibilityLabel(tr("Clear"))
                    }
                    Button(tr("Done")) {
                        withAnimation(.snappy) {
                            searching = false
                            query = ""
                        }
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .modifier(Glass(shape: Capsule()))
                .padding(.horizontal)
                .padding(.vertical, 6)
                .transition(.move(edge: .top).combined(with: .opacity))
            }
            Group {
                if showsComic, !searching, let comic = model.comic(buffer) {
                    ComicView(comic: comic, reporting: $reporting)
                } else {
                    LinesView(
                        buffer: buffer, replyTo: $replyTo, editingLine: $editingLine, reporting: $reporting,
                        query: searching ? query : "", startEditing: startEditing)
                }
            }
            // a tap in the conversation puts the keyboard away
            .simultaneousGesture(TapGesture().onEnded { typing = false })
            // the lines go on under the bar to type in, which floats over them
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    if let nicks = model.typing[buffer], !nicks.isEmpty {
                        Text(typingWords(nicks))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 3)
                            .modifier(Glass(shape: Capsule()))
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal)
                            .padding(.top, 4)
                    }
                    InputBar(
                        text: $text, replyTo: $replyTo, editingLine: $editingLine, picked: $picked,
                        canAttach: buf?.info.kind != .server, typing: $typing,
                        placeholder: buf?.info.kind == .server ? tr("Type a command…") : trf("Message {name}", ["name": buf?.name ?? ""]),
                        send: send)
                }
            }
        }
        .navigationTitle(buf?.info.kind == .server ? (model.nets[buf?.info.network ?? 0]?.info.name ?? "") : (buf?.name ?? ""))
        .inlineTitle()
        .toolbar {
            if buf?.info.kind != .server, model.comic(buffer) != nil {
                ToolbarItem(placement: .barTrailing) {
                    // the comic's balloon and the text's lines, as on Linux: the one you go to
                    Button {
                        withAnimation { model.setShowsComic(buffer, !showsComic) }
                    } label: {
                        Image(showsComic ? "TextMode" : "ComicMode")
                            .renderingMode(.template)
                            .resizable()
                            .scaledToFit()
                            .frame(width: 20, height: 20)
                            .contentTransition(.symbolEffect(.replace))
                    }
                    .accessibilityLabel(showsComic ? tr("Show as Text") : tr("Show as Comic"))
                }
            }
            if buf?.info.kind == .channel {
                ToolbarItem(placement: .barTrailing) {
                    // a second press closes the panel again
                    Button { withAnimation(.snappy) { showingMembers.toggle() } } label: {
                        Image(systemName: showingMembers ? "person.2.fill" : "person.2")
                    }
                        .accessibilityLabel(tr("People"))
                }
            }
            ToolbarItem(placement: .barTrailing) {
                BufferMenu(
                    buffer: buffer, searching: $searching, sharing: $sharing, editingTopic: $editingTopic,
                    showingBans: $showingBans)
            }
        }
        .sheet(item: $sharing) { s in ShareSheet(items: [s.image]) }
        .sheet(isPresented: $showingBans) { BansView(buffer: buffer) }
        .sheet(isPresented: $editingTopic) {
            TopicEditor(name: buf?.name ?? "", topic: strip(text: buf?.info.topic ?? "")) { t in
                model.input(buffer, "/topic \(t)")
            }
        }
        .drawer($showingMembers, edge: .trailing, width: 300) {
            MembersView(buffer: buffer) { withAnimation(.snappy) { showingMembers = false } }
        }
        .sheet(item: $picked) { f in
            UploadOffer(buffer: buffer, file: f) { url in text = text.isEmpty ? url : text + " " + url }
        }
        .sheet(item: Binding(get: { reporting.map(Reported.init) }, set: { reporting = $0?.line })) { r in
            ReportSheet(buffer: buffer, line: r.line)
        }
        #if DEBUG
            // for screenshots in the simulator: -offer 1 asks to send a picture
            .onAppear {
                if UserDefaults.standard.bool(forKey: "offer"),
                    let url = Bundle.main.url(forResource: "art/backgrounds/clouds", withExtension: "png"),
                    let data = try? Data(contentsOf: url)
                {
                    picked = Picked(name: "clouds.png", mime: "image/png", data: data)
                }
                // -say "text": typed in the buffer, as if by the user
                if let say = UserDefaults.standard.string(forKey: "say") { model.input(buffer, say) }
            }
        #endif
        .onChange(of: text) { old, new in
            if old.isEmpty != new.isEmpty, !new.hasPrefix("/") { model.typed(buffer, !new.isEmpty) }
        }
    }

    private var showsComic: Bool { model.showsComic(buffer) }

    private func typingWords(_ nicks: [String]) -> String {
        switch nicks.count {
        case 1: return trf("{nick} is typing…", ["nick": nicks[0]])
        case 2: return trf("{a} and {b} are typing…", ["a": nicks[0], "b": nicks[1]])
        default: return tr("Several people are typing…")
        }
    }

    private func startEditing(_ line: Line) {
        editingLine = line
        replyTo = nil
        text = line.text
        typing = true
    }

    private func send() {
        let t = text
        text = ""
        if case .matrix(let a) = model.backend(ofBuffer: buffer)?.1 {
            if let l = editingLine {
                editingLine = nil
                if t != l.text { a.edit(buffer: buffer, msgid: l.msgid, text: t) }
                return
            }
            if let r = replyTo, !t.hasPrefix("/") || t.hasPrefix("//") {
                replyTo = nil
                a.reply(buffer: buffer, msgid: r.msgid, text: t.hasPrefix("//") ? String(t.dropFirst()) : t)
                return
            }
        }
        replyTo = nil
        model.typed(buffer, false)
        for part in t.split(separator: "\n", omittingEmptySubsequences: true) {
            model.input(buffer, String(part))
        }
    }
}

struct InputBar: View {
    @Binding var text: String
    @Binding var replyTo: Line?
    @Binding var editingLine: Line?
    @Binding var picked: Picked?
    let canAttach: Bool
    var typing: FocusState<Bool>.Binding
    let placeholder: String
    let send: () -> Void

    var body: some View {
        VStack(spacing: 4) {
            if let r = replyTo ?? editingLine {
                HStack {
                    Image(systemName: editingLine != nil ? "pencil" : "arrowshape.turn.up.left")
                    Text(editingLine != nil ? tr("Editing") : trf("Answering {nick}", ["nick": r.nick]))
                        .font(.caption.weight(.semibold))
                    Text(strip(text: r.text)).font(.caption).lineLimit(1).foregroundStyle(.secondary)
                    Spacer()
                    Button {
                        if editingLine != nil { text = "" }
                        replyTo = nil
                        editingLine = nil
                    } label: { Image(systemName: "xmark.circle.fill") }
                        .accessibilityLabel(tr("Cancel"))
                }
                .padding(.horizontal)
            }
            HStack(alignment: .bottom) {
                if canAttach {
                    AttachButton(picked: $picked)
                }
                TextField(placeholder, text: $text, axis: .vertical)
                    .lineLimit(1...5)
                    .modifier(FieldStyle())
                    .focused(typing)
                    .submitLabel(.send)
                    .onSubmit(send)
                    .autocorrectionDisabled(text.hasPrefix("/"))
                    .sentences(!text.hasPrefix("/"))
                SendButton(action: send)
                    .disabled(text.isEmpty)
                    .accessibilityLabel(tr("Send"))
            }
            .padding(.horizontal)
            .padding(.vertical, 8)
        }
        .modifier(BarBackground())
    }
}

struct SendButton: View {
    let action: () -> Void

    var body: some View {
        if #available(iOS 26, macOS 26, *) {
            Button(action: action) {
                Image(systemName: "arrow.up").font(.body.weight(.semibold)).frame(width: 26, height: 26)
            }
            .buttonStyle(.glassProminent)
            .buttonBorderShape(.circle)
        } else {
            Button(action: action) { Image(systemName: "arrow.up.circle.fill").font(.title2) }
        }
    }
}

/// The line to type in: a capsule of glass (iOS 26), else a rounded field.
struct FieldStyle: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 26, macOS 26, *) {
            content
                // the glass is the field's frame (the Mac would draw one of its own too)
                .textFieldStyle(.plain)
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .glassEffect(.regular.interactive(), in: RoundedRectangle(cornerRadius: 20))
        } else {
            content.textFieldStyle(.roundedBorder)
        }
    }
}

/// Liquid Glass where the system has it (iOS 26), else the bar's material.
struct Glass<S: Shape>: ViewModifier {
    let shape: S
    func body(content: Content) -> some View {
        if #available(iOS 26, macOS 26, *) {
            content.glassEffect(.regular, in: shape)
        } else {
            content.background(.bar, in: shape)
        }
    }
}

struct BarBackground: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 26, macOS 26, *) {
            // the controls float on glass over the conversation
            content
        } else {
            content.background(.bar)
        }
    }
}

/// Change a channel's topic: room for a long one.
struct TopicEditor: View {
    @Environment(\.dismiss) private var dismiss
    let name: String
    @State var topic: String
    let save: (String) -> Void
    @FocusState private var focused: Bool

    init(name: String, topic: String, save: @escaping (String) -> Void) {
        self.name = name
        _topic = State(initialValue: topic)
        self.save = save
    }

    var body: some View {
        NavigationStack {
            Form {
                TextField(tr("Topic"), text: $topic, axis: .vertical)
                    .lineLimit(4...12)
                    .focused($focused)
            }
            .appForm()
            .navigationTitle(trf("Topic of {channel}", ["channel": name]))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Save")) {
                        save(topic.replacingOccurrences(of: "\n", with: " "))
                        dismiss()
                    }
                }
            }
            .onAppear { focused = true }
        }
        .presentationDetents([.medium, .large])
    }
}

/// The lines as text, newest at the bottom.
struct LinesView: View {
    @Environment(AppModel.self) private var model
    @Environment(Pane.self) private var pane
    let buffer: UInt64
    @Binding var replyTo: Line?
    @Binding var editingLine: Line?
    @Binding var reporting: Line?
    /// only the lines with these words (searching), "" all
    var query = ""
    let startEditing: (Line) -> Void
    /// folds of joins and parts opened by the user (by their first line)
    @State private var opened: Set<UInt64> = []
    /// the button for older messages, to scroll to
    static let top = "older"
    /// the row at the top when older lines were asked for
    @State private var loadingFrom: UInt64?
    /// the newest line is in sight (else the user is reading back)
    @State private var atEnd = true
    /// the end, to scroll to
    static let end = "newest"
    /// the scroll view, for where the end is in it
    static let space = "lines"
    @State private var height: CGFloat = 0
    /// the end is more than a screen away
    @State private var far = false

    var body: some View {
        // only what is shown: a line without words would still take a row
        let q = query.trimmingCharacters(in: .whitespaces)
        let lines = (model.lines[buffer] ?? []).compactMap { l in
            model.words(l, buffer).flatMap { $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : Shown(line: l, words: $0) }
        }.filter { q.isEmpty || $0.words.localizedCaseInsensitiveContains(q) || $0.line.nick.localizedCaseInsensitiveContains(q) }
        let layout = model.textLayout
        let rows = Self.folded(lines, compact: model.string("joins") == "compact" && q.isEmpty)
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2 + layout.spacing) {
                    if model.hasHistory(buffer), q.isEmpty {
                        // at the top: older messages, by hand or by scrolling there (as on Linux)
                        Button(tr("Load Older Messages")) { older(rows) }
                            .font(.footnote)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 8)
                            .onAppear { older(rows) }
                            .id(Self.top)
                    }
                    ForEach(rows, id: \.id) { row in
                        if row.lines.count == 1 || opened.contains(row.id) {
                            ForEach(row.lines, id: \.line.id) { s in
                                VStack(alignment: .leading, spacing: 4) {
                                    LineRow(
                                        line: s.line, words: s.words, timestamps: model.bool("show_timestamps"),
                                        formatting: model.bool("mirc_colors"), nickColors: model.bool("nick_colors"),
                                        layout: layout)
                                        .contextMenu { menu(s.line) }
                                    LinePreviews(buffer: buffer, line: s.line)
                                }
                                .id(s.line.id)
                            }
                            if row.lines.count > 1 {
                                foldRow(row, layout: layout, open: true)
                            }
                        } else {
                            foldRow(row, layout: layout, open: false).id(row.lines.last?.line.id ?? row.id)
                        }
                    }
                    // whether the end is in sight: only then do new lines take the view along
                    Color.clear.frame(height: 1)
                        .onAppear { atEnd = true }
                        .onDisappear { atEnd = false }
                        .id(Self.end)
                }
                .farFromEnd(Self.space, height, $far)
                .padding(.horizontal)
                .padding(.vertical, 6)
            }
            .coordinateSpace(.named(Self.space))
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
            .defaultScrollAnchor(.bottom)
            .scrollDismissesKeyboard(.interactively)
            .overlay(alignment: .bottomTrailing) {
                if !atEnd && far { JumpButton { scrollToEnd(proxy, Self.end) } }
            }
            .animation(.default, value: !atEnd && far)
            .onChange(of: lines.last?.line.id) { _, last in
                if let last, atEnd { withAnimation { proxy.scrollTo(last, anchor: .bottom) } }
            }
            #if DEBUG
                // -top: scrolled to the top, as by hand (to try loading older messages)
                .task {
                    guard UserDefaults.standard.bool(forKey: "top") else { return }
                    try? await Task.sleep(for: .seconds(3))
                    proxy.scrollTo(Self.top, anchor: .top)
                }
            #endif
            // the older lines came above: what was at the top stays in sight
            .onChange(of: lines.first?.line.id) { _, _ in
                if let top = loadingFrom {
                    loadingFrom = nil
                    // once the new rows are laid out, and again once they are measured (a lazy
                    // stack guesses the height of rows it has not drawn)
                    Task {
                        for wait in [0, 100, 250] {
                            try? await Task.sleep(for: .milliseconds(wait))
                            proxy.scrollTo(top, anchor: .top)
                        }
                    }
                }
            }
        }
    }

    /// Ask for the lines before the first row, and remember that row to keep it in sight.
    private func older(_ rows: [Row]) {
        if let r = rows.first {
            loadingFrom = r.lines.count == 1 || opened.contains(r.id) ? r.id : (r.lines.last?.line.id ?? r.id)
        }
        model.more(buffer)
    }

    private var isMatrix: Bool {
        if case .matrix = model.backend(ofBuffer: buffer)?.1 { return true }
        return false
    }

    /// A row of the text: a line, or (compact) a run of joins, parts, quits and nick changes.
    struct Row {
        let lines: [Shown]
        var id: UInt64 { lines.first?.line.id ?? 0 }
    }

    static func folds(_ l: Line) -> Bool { [.join, .part, .quit, .nick].contains(l.kind) && !l.own }

    static func folded(_ lines: [Shown], compact: Bool) -> [Row] {
        guard compact else { return lines.map { Row(lines: [$0]) } }
        var out: [Row] = []
        var run: [Shown] = []
        for s in lines {
            if folds(s.line) {
                run.append(s)
                continue
            }
            if !run.isEmpty { out.append(Row(lines: run)) }
            run = []
            out.append(Row(lines: [s]))
        }
        if !run.isEmpty { out.append(Row(lines: run)) }
        return out
    }

    /// A fold in one line, as on Linux: who came, went and changed names; a tap opens it.
    private func foldRow(_ row: Row, layout: TextLayout, open: Bool) -> some View {
        Button {
            withAnimation(.snappy) {
                if open { opened.remove(row.id) } else { opened.insert(row.id) }
            }
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if model.bool("show_timestamps"), layout.time == .column, let t = row.lines.first?.line.time {
                    Text(Date(timeIntervalSince1970: t), format: .dateTime.hour().minute())
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.tertiary)
                        .frame(width: layout.timeWidth, alignment: .leading)
                }
                Text(open ? "⊖" : "⊕").foregroundStyle(.tint)
                Text(open ? tr("Fold") : Self.summary(row.lines.map(\.line)))
                    .font(layout.font)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    /// "alice, bob came in · carol left · dave is now known as d": the Linux app's words.
    static func summary(_ lines: [Line]) -> String {
        func names(_ nicks: [String]) -> String {
            var seen: [String] = []
            for n in nicks where !seen.contains(n) { seen.append(n) }
            if seen.count <= 4 { return seen.joined(separator: ", ") }
            return trf("{names} and {n} more", ["names": seen.prefix(3).joined(separator: ", "), "n": "\(seen.count - 3)"])
        }
        var parts: [String] = []
        for (kind, one, many) in [
            (LineKind.join, "{n} joined", "{names} joined"), (.part, "{n} left", "{names} left"),
            (.quit, "{n} quit", "{names} quit"),
        ] {
            let who = lines.filter { $0.kind == kind }.map(\.nick)
            if Set(who).count == 1 {
                parts.append(trf(one, ["n": who[0]]))
            } else if !who.isEmpty {
                parts.append(trf(many, ["names": names(who)]))
            }
        }
        let nicks = lines.filter { $0.kind == .nick }
        for l in nicks.prefix(3) {
            parts.append(trf("{o} is now known as {n}", ["o": l.nick, "n": l.args.first ?? ""]))
        }
        if nicks.count > 3 { parts.append(trf("{n} more nick changes", ["n": "\(nicks.count - 3)"])) }
        return parts.joined(separator: " · ")
    }

    @ViewBuilder
    private func menu(_ line: Line) -> some View {
        Button(tr("Copy"), systemImage: "doc.on.doc") { Clipboard.copy(strip(text: line.text)) }
        if isMatrix, !line.msgid.isEmpty, model.isTalk(line), !line.deleted,
            case .matrix(let a) = model.backend(ofBuffer: buffer)?.1
        {
            Button(tr("Answer"), systemImage: "arrowshape.turn.up.left") {
                editingLine = nil
                replyTo = line
            }
            Menu(tr("React"), systemImage: "face.smiling") {
                ForEach(["👍", "❤️", "😂", "😮", "😢", "🎈"], id: \.self) { e in
                    Button(e) { a.react(buffer: buffer, msgid: line.msgid, key: e) }
                }
            }
            if line.threadReplies > 0 {
                Button(tr("Open Thread"), systemImage: "bubble.left.and.bubble.right") {
                    if let t = a.openThread(buffer: buffer, msgid: line.msgid) { pane.selected = t }
                }
            }
            if line.own {
                Button(tr("Edit"), systemImage: "pencil") { startEditing(line) }
                Button(tr("Delete"), systemImage: "trash", role: .destructive) {
                    a.delete(buffer: buffer, msgid: line.msgid)
                }
            }
        }
        if !line.own, model.isTalk(line), !line.nick.isEmpty {
            Divider()
            ModerationButtons(buffer: buffer, line: line, reporting: $reporting)
        }
    }
}

/// A line with its words.
struct Shown {
    let line: Line
    let words: String
}

struct LineRow: View {
    @Environment(\.colorScheme) private var scheme
    let line: Line
    let words: String
    let timestamps: Bool
    /// IRC's colours, bold, italic... shown (else taken out)
    var formatting = true
    var nickColors = true
    var layout = TextLayout()

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let q = line.reply, !q.text.isEmpty {
                Text("↳ \(q.nick): \(strip(text: q.text))")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    // in line with the words
                    .padding(.leading, (timeColumn ? layout.timeWidth + 6 : 0) + (layout.column ? TextLayout.nickWidth + 6 : 0))
            }
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if timeColumn {
                    Text(timeWords)
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.tertiary)
                        .frame(width: layout.timeWidth, alignment: .leading)
                }
                if layout.column {
                    // the nick right-aligned in its column, the words beside it
                    Text(who)
                        .font(layout.font)
                        .lineLimit(1)
                        .truncationMode(.head)
                        .frame(width: TextLayout.nickWidth, alignment: .trailing)
                    words(inlineTime + said)
                } else {
                    words(inlineTime + who + said)
                }
            }
            if !line.reactions.isEmpty || line.threadReplies > 0 {
                HStack(spacing: 6) {
                    ForEach(line.reactions, id: \.key) { r in
                        Text(r.count > 1 ? "\(r.key) \(r.count)" : r.key)
                            .font(.caption)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(Capsule().fill(r.own ? Color.accentColor.opacity(0.25) : Color.secondary.opacity(0.15)))
                    }
                    if line.threadReplies > 0 {
                        Text("💬 \(line.threadReplies)").font(.caption)
                    }
                }
                .padding(.leading, (timeColumn ? layout.timeWidth + 6 : 0) + (layout.column ? TextLayout.nickWidth + 6 : 0))
            }
        }
        .padding(.vertical, 1)
        .background(line.highlight ? Color.yellow.opacity(0.18) : .clear)
    }

    private var timeColumn: Bool { timestamps && layout.time == .column }

    private var timeWords: String {
        let d = Date(timeIntervalSince1970: line.time)
        return layout.seconds
            ? d.formatted(.dateTime.hour().minute().second()) : d.formatted(.dateTime.hour().minute())
    }

    /// The time in the line itself, when it is not in a column.
    private var inlineTime: AttributedString {
        guard timestamps, layout.time == .inline else { return AttributedString() }
        var t = AttributedString(timeWords + " ")
        t.foregroundColor = .secondary
        t.platformColor(.secondary)
        t.platformFont(layout.platformFont())
        return t
    }

    /// The words of a line, aligned as the settings say.
    @ViewBuilder
    private func words(_ text: AttributedString) -> some View {
        if layout.alignment == .justified {
            JustifiedText(text: uiText(linked(text)), spacing: layout.spacing)
        } else {
            Text(linked(text))
                .font(layout.font)
                .lineSpacing(layout.spacing)
                .multilineTextAlignment(layout.textAlignment)
                .textSelection(.enabled)
                .foregroundStyle(color)
                .frame(maxWidth: .infinity, alignment: layout.frameAlignment)
        }
    }

    /// For UIKit: the base font and colour where a run has none of its own.
    private func uiText(_ text: AttributedString) -> NSAttributedString {
        let s = NSMutableAttributedString(
            attributedString: text.platform)
        let all = NSRange(location: 0, length: s.length)
        let base = PlatformColor(color)
        s.enumerateAttributes(in: all) { attrs, range, _ in
            if attrs[.font] == nil { s.addAttribute(.font, value: layout.platformFont(), range: range) }
            if attrs[.foregroundColor] == nil { s.addAttribute(.foregroundColor, value: base, range: range) }
        }
        return s
    }

    private var color: Color {
        switch line.kind {
        case .privmsg, .action, .notice: return line.code == "undecryptable" ? .secondary : .primary
        case .error: return .red
        default: return .secondary
        }
    }

    /// IRC's formatting codes as styles (the core reads them).
    static func formatted(_ text: String, font base: Font = .body, layout: TextLayout? = nil) -> AttributedString {
        var out = AttributedString()
        for span in formatSpans(text: text) {
            var a = AttributedString(span.text)
            let st = span.style
            var font = base
            if st.mono { font = font.monospaced() }
            if st.bold { font = font.bold() }
            if st.italic { font = font.italic() }
            if st.bold || st.italic || st.mono {
                a.font = font
                if let layout { a.platformFont(layout.platformFont(bold: st.bold, italic: st.italic, mono: st.mono)) }
            }
            if st.underline {
                a.underlineStyle = .single
                a.platformUnderline()
            }
            if st.strike {
                a.strikethroughStyle = .single
                a.platformStrike()
            }
            let (fg, bg) = st.reverse ? (st.bg, st.fg) : (st.fg, st.bg)
            if let c = fg.flatMap(Color.init(hex:)) {
                a.foregroundColor = c
                a.platformColor(c)
            }
            if let c = bg.flatMap(Color.init(hex:)) {
                a.backgroundColor = c
                a.platformBackground(c)
            }
            out += a
        }
        return out
    }

    /// Who said it: <nick> talk, * nick acts, -nick- notice; in a column without the
    /// brackets of talk.
    private var who: AttributedString {
        var w = ""
        if !line.nick.isEmpty {
            switch line.kind {
            case .privmsg: w = layout.column ? line.nick : (layout.brackets ? "<\(line.nick)> " : "\(line.nick): ")
            case .action: w = layout.column ? "* \(line.nick)" : "* \(line.nick) "
            case .notice: w = layout.column ? "-\(line.nick)-" : "-\(line.nick)- "
            default: break
            }
        }
        var s = AttributedString(w)
        s.font = layout.font.weight(.semibold)
        s.platformFont(layout.platformFont(bold: true))
        if nickColors, !line.own, let c = Color(hex: NickColors.color(line.nick, dark: scheme == .dark)) {
            s.foregroundColor = c
            s.platformColor(c)
        }
        return s
    }

    /// The words.
    private var said: AttributedString {
        var s = formatting ? Self.formatted(words, font: layout.font, layout: layout) : AttributedString(strip(text: words))
        if line.edited { s += AttributedString(" " + tr("(edited)")) }
        return s
    }

    /// With links that open on a tap.
    private func linked(_ text: AttributedString) -> AttributedString {
        var s = text
        if let d = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue) {
            let plain = String(s.characters)
            for m in d.matches(in: plain, range: NSRange(plain.startIndex..., in: plain)) {
                if let url = m.url, let r = Range(m.range, in: plain),
                    let lo = AttributedString.Index(r.lowerBound, within: s),
                    let hi = AttributedString.Index(r.upperBound, within: s)
                {
                    s[lo..<hi].link = url
                }
            }
        }
        return s
    }
}

/// The people in a channel, in a panel from the right.
struct MembersView: View {
    @Environment(AppModel.self) private var model
    let buffer: UInt64
    let close: () -> Void
    /// someone to kick or ban, and how
    @State private var removing: Removal?
    @State private var reason = ""
    @State private var mask = ""

    var body: some View {
        VStack(spacing: 0) {
            let isup = model.session.isupport(network: model.bufs[buffer]?.info.network ?? 0)
            let members = (model.members[buffer] ?? []).sorted {
                let (a, b) = (isup?.rank(prefixes: $0.prefix) ?? 99, isup?.rank(prefixes: $1.prefix) ?? 99)
                return a != b ? a < b : $0.nick.lowercased() < $1.nick.lowercased()
            }
            DrawerHeader(title: trf("{n} people", ["n": "\(members.count)"])) {
                Button { close() } label: { Image(systemName: "xmark") }
                    .accessibilityLabel(tr("Done"))
            }
            List(members, id: \.nick) { m in
                HStack {
                    Text(m.prefix).monospaced().foregroundStyle(.secondary).frame(width: 18)
                    Text(m.nick).foregroundStyle(m.away ? .secondary : .primary)
                    if model.isIgnored(buffer, m.nick) {
                        Spacer()
                        Image(systemName: "speaker.slash").foregroundStyle(.secondary)
                            .accessibilityLabel(tr("Ignored"))
                    }
                }
                .contextMenu {
                    Button(tr("Who is this?"), systemImage: "person.text.rectangle") {
                        close()
                        model.whois(buffer, m.nick)
                    }
                    if m.nick != model.myNick(model.bufs[buffer]?.info.network ?? 0) {
                        Button(tr("Private message"), systemImage: "bubble.left") {
                            close()
                            model.input(buffer, "/query \(m.nick)")
                        }
                        let on = model.isIgnored(buffer, m.nick)
                        Button(on ? tr("Stop ignoring") : tr("Ignore"), systemImage: on ? "speaker.wave.2" : "speaker.slash") {
                            model.ignore(buffer, m.nick, !on)
                        }
                    }
                    if model.amOperator(buffer) {
                        // as on Linux: what an operator can do about someone
                        Section {
                            if m.prefix.contains("@") {
                                Button(tr("Take operator")) { model.input(buffer, "/mode -o \(m.nick)") }
                            } else {
                                Button(tr("Make operator")) { model.input(buffer, "/mode +o \(m.nick)") }
                            }
                            if m.prefix.contains("+") {
                                Button(tr("Take voice")) { model.input(buffer, "/mode -v \(m.nick)") }
                            } else {
                                Button(tr("Give voice")) { model.input(buffer, "/mode +v \(m.nick)") }
                            }
                        }
                        if m.nick != model.myNick(model.bufs[buffer]?.info.network ?? 0) {
                            Section {
                                Button(tr("Kick…"), role: .destructive) { remove(m, kick: true, ban: false) }
                                Button(tr("Ban…"), role: .destructive) { remove(m, kick: false, ban: true) }
                                Button(tr("Kick and ban…"), role: .destructive) { remove(m, kick: true, ban: true) }
                            }
                        }
                    }
                }
                .listRowBackground(Color.clear)
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
        }
        .alert(removing.map { $0.title } ?? "", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } })) {
            if removing?.ban == true {
                TextField(tr("Ban mask"), text: $mask).plainTyping()
            }
            if removing?.kick == true {
                TextField(tr("Reason (optional)"), text: $reason)
            }
            Button(removing?.kick == true ? tr("Kick") : tr("Ban"), role: .destructive) {
                guard let r = removing else { return }
                if r.ban, !mask.isEmpty { model.input(buffer, "/mode +b \(mask)") }
                if r.kick { model.input(buffer, "/kick \(r.nick) \(reason)".trimmingCharacters(in: .whitespaces)) }
                removing = nil
            }
            Button(tr("Cancel"), role: .cancel) { removing = nil }
        } message: {
            if let r = removing, r.ban, r.masks.count > 1 {
                Text(trf("Other masks: {masks}", ["masks": r.masks.dropFirst().joined(separator: "  ")]))
            }
        }
    }

    private func remove(_ m: Member, kick: Bool, ban: Bool) {
        let masks = Self.banMasks(m.nick, m.host)
        mask = masks[0]
        reason = ""
        removing = Removal(nick: m.nick, kick: kick, ban: ban, masks: masks)
    }

    /// As on Linux: the host, the user at the host, the nick, all of it.
    static func banMasks(_ nick: String, _ host: String?) -> [String] {
        guard let host, let at = host.firstIndex(of: "@") else { return ["\(nick)!*@*"] }
        let user = host[..<at], h = host[host.index(after: at)...]
        return ["*!*@\(h)", "*!\(user)@\(h)", "\(nick)!*@*", "\(nick)!\(user)@\(h)"]
    }

    struct Removal {
        let nick: String
        let kick: Bool
        let ban: Bool
        let masks: [String]
        var title: String {
            kick && ban ? trf("Kick and ban {nick}", ["nick": nick])
                : kick ? trf("Kick {nick}", ["nick": nick]) : trf("Ban {nick}", ["nick": nick])
        }
    }
}

/// Each nick its own colour, from the same palettes and hash as the Linux app's theme.
enum NickColors {
    static let light = [
        "#c01c28", "#1c71d8", "#26a269", "#e66100", "#813d9c", "#0b8a9a", "#a51d2d", "#986a44",
        "#3584e4", "#2ec27e", "#c64600", "#9141ac", "#1a5fb4", "#63452c",
    ]
    static let dark = [
        "#ff7b63", "#78aeed", "#8ff0a4", "#ffbe6f", "#dc8add", "#5cd8e6", "#f66151", "#cdab8f",
        "#99c1f1", "#57e389", "#ffa348", "#c061cb", "#62a0ea", "#deddda",
    ]

    static func color(_ nick: String, dark: Bool) -> String {
        var h: UInt32 = 5381
        for c in nick.lowercased().utf8 { h = (h &* 33) ^ UInt32(c) }
        let pal = dark ? Self.dark : light
        return pal[Int(h % UInt32(pal.count))]
    }
}

extension Color {
    /// "#rrggbb"
    init?(hex: String) {
        guard hex.hasPrefix("#"), hex.count == 7, let v = UInt32(hex.dropFirst(), radix: 16) else { return nil }
        self.init(
            red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255,
            blue: Double(v & 0xff) / 255)
    }
}
