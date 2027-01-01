// The comic of a buffer: its panels in rows that fill the width, newest at the bottom. The
// core draws each panel; a tap on a link in a balloon opens it.
import BalloonCore
import SwiftUI

struct ComicView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var scheme
    let comic: ComicBuf
    @Binding var reporting: Line?
    /// how many panels there were when older messages were asked for
    @State private var loadingFrom: Int?
    /// the newest panel is in sight (else the user is reading back)
    @State private var atEnd = true
    @State private var height: CGFloat = 0
    /// the end is more than a screen away
    @State private var far = false

    /// Comic Chat: MINUNITPANELWIDTH, 2.3 inch
    static let minPanel: CGFloat = 170
    /// the smallest a panel gets when the user asks for more of them in a row
    static let smallestPanel: CGFloat = 90
    static let gap: CGFloat = 8

    var body: some View {
        GeometryReader { geo in
            let cols = columns(geo.size.width)
            let _ = comic.columns = cols
            let side = (geo.size.width - Self.gap * CGFloat(cols + 1)) / CGFloat(cols)
            if comic.panels.isEmpty {
                ContentUnavailableView(
                    tr("No comic yet"), systemImage: "bubble.left.and.bubble.right",
                    description: Text(tr("When people talk here, it becomes a comic strip.")))
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            if model.hasHistory(comic.buffer) {
                                // at the top: older messages (as on Linux)
                                Color.clear.frame(height: 1)
                                    .onAppear {
                                        loadingFrom = comic.panels.count
                                        model.more(comic.buffer)
                                    }
                                    .id(LinesView.top)
                            }
                            LazyVGrid(
                                columns: Array(repeating: GridItem(.fixed(side), spacing: Self.gap), count: cols),
                                spacing: Self.gap
                            ) {
                                ForEach(comic.panels, id: \.seq) { p in
                                    PanelView(panel: p, side: side, buffer: comic.buffer, restyled: comic.restyled, reporting: $reporting)
                                        .id(p.seq)
                                        .modifier(OnScreen { on in
                                            if on { comic.onScreen.insert(p.seq) } else { comic.onScreen.remove(p.seq) }
                                        })
                                }
                            }
                            .padding(Self.gap)
                            // whether the end is in sight: only then do new panels take the view along
                            Color.clear.frame(height: 1)
                                .onAppear { atEnd = true }
                                .onDisappear { atEnd = false }
                                .id(LinesView.end)
                        }
                        .farFromEnd(LinesView.space, geo.size.height, $far)
                    }
                    .coordinateSpace(.named(LinesView.space))
                    .defaultScrollAnchor(.bottom)
                    .scrollDismissesKeyboard(.interactively)
                    .overlay(alignment: .bottomTrailing) {
                        if !atEnd && far { JumpButton { scrollToEnd(proxy, LinesView.end) } }
                    }
                    .animation(.default, value: !atEnd && far)
                    #if DEBUG
                        // -top: scrolled to the top, as by hand (to try loading older messages)
                        .task {
                            guard UserDefaults.standard.bool(forKey: "top") else { return }
                            try? await Task.sleep(for: .seconds(3))
                            proxy.scrollTo(LinesView.top, anchor: .top)
                        }
                    #endif
                    .onChange(of: "\(comic.replays)/\(comic.panels.count)/\(comic.panels.last?.seq ?? 0)") { was, _ in
                        let panels = comic.panels
                        let anew = !was.hasPrefix("\(comic.replays)/")
                        if anew, let n = loadingFrom {
                            // the older panels came above (the strip is drawn anew): what was at
                            // the top stays in sight
                            loadingFrom = nil
                            if panels.count > n {
                                let top = panels[panels.count - n].seq
                                // again once the new panels are measured (a lazy grid guesses)
                                Task {
                                    for wait in [0, 100, 250] {
                                        try? await Task.sleep(for: .milliseconds(wait))
                                        proxy.scrollTo(top, anchor: .top)
                                    }
                                }
                            }
                        } else if let last = panels.last, atEnd {
                            withAnimation { proxy.scrollTo(last.seq, anchor: .bottom) }
                        }
                    }
                }
            }
        }
        .background(model.comicPaper.page(dark: model.comicDark(scheme)))
    }

    private func columns(_ width: CGFloat) -> Int {
        let fit = max(1, Int((width - Self.gap) / (Self.minPanel + Self.gap)))
        let want = Int(model.double("comic_panels_per_row"))
        guard want > 0 else { return fit }
        // as many as asked, as long as a panel stays readable
        return max(1, min(want, Int((width - Self.gap) / (Self.smallestPanel + Self.gap))))
    }
}

struct PanelView: View {
    @Environment(AppModel.self) private var model
    @Environment(Pane.self) private var pane
    @Environment(\.colorScheme) private var scheme
    @Environment(\.displayScale) private var scale
    @Environment(\.openURL) private var openURL
    let panel: Panel
    let side: CGFloat
    let buffer: UInt64
    let restyled: Int
    @Binding var reporting: Line?
    @State private var drawn: PanelImage?

    var body: some View {
        ZStack {
            if let image = (cached ?? drawn)?.image {
                Image(decorative: image, scale: scale)
                    .resizable()
                    .interpolation(.high)
            } else {
                Rectangle().fill(model.comicPaper.paperColor(dark: dark))
            }
        }
        .frame(width: side, height: side)
        .contentShape(Rectangle())
        .onTapGesture { at in tapped(at) }
        .contextMenu {
            // a long press: what can be done about who speaks in the panel
            ForEach(said, id: \.id) { line in
                Section(line.nick + ": " + strip(text: line.text)) {
                    ModerationButtons(buffer: buffer, line: line, reporting: $reporting)
                }
            }
        }
        .accessibilityElement()
        .accessibilityLabel(words)
        .task(id: cacheKey) { await draw() }
    }

    /// The panel as it is drawn now: drawn once, kept a while (going back to a channel is quick).
    private var cacheKey: String {
        "\(buffer)/\(panel.seq)/\(panel.rev)/\(Int(side * scale))/\(pictureState)/\(restyled)/\(model.background(buffer))/\(model.comicStyle(dark: dark))"
    }

    private var cached: PanelImage? { model.panelImages.object(forKey: cacheKey as NSString) }

    private var links: [LinkArea] { (cached ?? drawn)?.links ?? [] }

    private func draw() async {
        let key = cacheKey
        if let c = model.panelImages.object(forKey: key as NSString) {
            drawn = c
            return
        }
        let px = UInt32(max(1, side * scale))
        let renderer = model.renderer(for: model.background(buffer), dark: dark)
        let p = panel
        let picture = panel.kind == "image" ? model.preview(panel.url)?.picture : nil
        let loading = panel.kind == "image" && model.previewPending(panel.url)
        let drawing = await Task.detached(priority: .userInitiated) {
            renderer.panel(panel: p, width: px, height: px, picture: picture, loading: loading)
        }.value
        guard let drawing, !Task.isCancelled, let image = cgImage(drawing) else { return }
        let done = PanelImage(image: image, links: drawing.links)
        model.panelImages.setObject(done, forKey: key as NSString, cost: Int(px * px * 4))
        drawn = done
    }

    private func tapped(_ at: CGPoint) {
        // link areas are in the core's panel units, 252 to a side
        let x = at.x * 252 / side
        let y = at.y * 252 / side
        guard
            let l = links.first(where: {
                !$0.url.hasPrefix("balloon-message:")
                    && x >= $0.x - 2 && x <= $0.x + $0.w + 2 && y >= $0.y - 2 && y <= $0.y + $0.h + 2
            })
        else { return }
        if l.url.hasPrefix(ComicBuf.threadLink) {
            let msgid = String(l.url.dropFirst(ComicBuf.threadLink.count))
            if case .matrix(let a) = model.backend(ofBuffer: buffer)?.1,
                let t = a.openThread(buffer: buffer, msgid: msgid)
            {
                pane.selected = t
            }
        } else if let url = URL(string: l.url), ["http", "https"].contains(url.scheme?.lowercased() ?? "") {
            openURL(url)
        }
    }

    private var dark: Bool { model.comicDark(scheme) }

    /// An image panel draws again when its picture comes.
    private var pictureState: String {
        guard panel.kind == "image" else { return "" }
        if model.previews[panel.url] != nil { return "got" }
        return model.previewPending(panel.url) ? "loading" : "none"
    }

    /// The lines of others the panel's balloons say (a balloon knows its line by id).
    private var said: [Line] {
        let ids = Set(panel.balloons.compactMap { UInt64($0.msgid) })
        return (model.lines[buffer] ?? []).filter { ids.contains($0.id) && !$0.own }
    }

    /// What VoiceOver reads: who says what.
    private var words: String {
        if !panel.title.isEmpty { return panel.title }
        return panel.balloons.map { b in
            let who = b.actor >= 0 && Int(b.actor) < panel.actors.count ? panel.actors[Int(b.actor)].nick + ": " : ""
            return who + b.lines.joined(separator: " ")
        }.joined(separator: ". ")
    }
}

/// A drawn panel, and where its links are.
final class PanelImage {
    let image: CGImage
    let links: [LinkArea]
    init(image: CGImage, links: [LinkArea]) {
        self.image = image
        self.links = links
    }
}

/// Tells whether a panel is on the screen (at least half of it); before iOS 18, whether the
/// grid has made it.
struct OnScreen: ViewModifier {
    let changed: (Bool) -> Void
    func body(content: Content) -> some View {
        if #available(iOS 18, macOS 15, *) {
            content
                .onScrollVisibilityChange(threshold: 0.5, changed)
                .onDisappear { changed(false) }
        } else {
            content.onAppear { changed(true) }.onDisappear { changed(false) }
        }
    }
}
