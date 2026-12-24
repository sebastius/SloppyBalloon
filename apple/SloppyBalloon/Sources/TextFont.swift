// The letters of the text view: a kind of font and a size, chosen in the settings. Comic
// Relief, the comic's own font, comes with the app.
import BalloonCore
import CoreText
import SwiftUI

enum TextFont {
    /// (setting, name) of the kinds of font
    static let kinds: [(String, String)] = [
        ("system", "System"), ("monospaced", "Monospace"), ("serif", "Serif"), ("rounded", "Rounded"),
        ("comic", "Comic Relief"),
    ]
    /// the sizes to choose from; 0: the system's (and so its text size setting)
    static let sizes: [Double] = [0, 9, 10, 11, 12, 13, 14, 15, 16, 17, 19, 21, 24]
    /// room between lines, in points
    static let spacings: [Double] = [0, 2, 4, 6, 8, 12]

    /// Comic Relief for the text views (the comic itself draws with the core's copy).
    static func register() {
        for name in ["ComicRelief-Regular", "ComicRelief-Bold"] {
            if let url = Bundle.main.url(forResource: "fonts/\(name)", withExtension: "ttf") {
                CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
            }
        }
    }

    /// The system's size for text.
    static var bodySize: Double {
        Double(PlatformFont.preferredFont(forTextStyle: .body).pointSize)
    }

    /// The same font for UIKit or AppKit (justified text is drawn by them).
    static func platformFont(kind: String, size: Double, bold: Bool = false, italic: Bool = false, mono: Bool = false) -> PlatformFont {
        let base = CGFloat(size > 0 ? size : bodySize)
        var f: PlatformFont
        switch mono ? "monospaced" : kind {
        case "monospaced": f = .monospacedSystemFont(ofSize: base, weight: .regular)
        case "comic": f = PlatformFont(name: "ComicRelief-Regular", size: base) ?? .systemFont(ofSize: base)
        case "serif", "rounded":
            let d = PlatformFont.systemFont(ofSize: base).fontDescriptor.withDesign(kind == "serif" ? .serif : .rounded)
            f = d.flatMap { PlatformFont(descriptor: $0, size: base) } ?? .systemFont(ofSize: base)
        default: f = .systemFont(ofSize: base)
        }
        #if os(macOS)
            var traits = f.fontDescriptor.symbolicTraits
            if bold { traits.insert(.bold) }
            if italic { traits.insert(.italic) }
            f = PlatformFont(descriptor: f.fontDescriptor.withSymbolicTraits(traits), size: base) ?? f
        #else
            var traits = f.fontDescriptor.symbolicTraits
            if bold { traits.insert(.traitBold) }
            if italic { traits.insert(.traitItalic) }
            if let d = f.fontDescriptor.withSymbolicTraits(traits) { f = UIFont(descriptor: d, size: base) }
        #endif
        return f
    }

    static func font(kind: String, size: Double) -> Font {
        let base = size > 0 ? size : bodySize
        switch kind {
        case "monospaced": return size > 0 ? .system(size: base, design: .monospaced) : .body.monospaced()
        case "serif": return size > 0 ? .system(size: base, design: .serif) : .system(.body, design: .serif)
        case "rounded": return size > 0 ? .system(size: base, design: .rounded) : .system(.body, design: .rounded)
        case "comic": return .custom("Comic Relief", size: base, relativeTo: .body)
        default: return size > 0 ? .system(size: base) : .body
        }
    }
}

extension AppModel {
    var textFont: Font {
        TextFont.font(kind: string("apple_text_font"), size: double("apple_text_size"))
    }

    /// How the text view lays out a line: its font, the room between lines, and whether the
    /// nicks stand in a column of their own, right-aligned (as in many IRC programs).
    var textLayout: TextLayout {
        let align = string("apple_text_alignment")
        return TextLayout(
            font: textFont, kind: string("apple_text_font"), size: double("apple_text_size"),
            spacing: double("apple_line_spacing"), column: string("apple_text_align") == "column",
            time: !bool("show_timestamps") ? .off : (string("apple_time_place") == "inline" ? .inline : .column),
            seconds: bool("apple_time_seconds"),
            alignment: TextLayout.Alignment(rawValue: align) ?? .leading,
            brackets: value("apple_nick_brackets") as? Bool ?? true)
    }
}

extension Line {
    /// A line to show the font with, in the settings.
    static let sample = Line(
        id: 0, time: 0, kind: .privmsg, nick: "alice", text: "", own: false, highlight: false, history: false,
        code: "", args: [], tags: [:], msgid: "", edited: false, deleted: false, reply: nil, reactions: [],
        threadReplies: 0)
    static let sample2 = Line(
        id: 1, time: 0, kind: .privmsg, nick: "bob", text: "", own: false, highlight: false, history: false,
        code: "", args: [], tags: [:], msgid: "", edited: false, deleted: false, reply: nil, reactions: [],
        threadReplies: 0)
}

struct TextLayout {
    enum Time { case off, column, inline }
    enum Alignment: String, CaseIterable { case leading, center, trailing, justified }

    var font = Font.body
    var kind = ""
    var size = 0.0
    var spacing = 0.0
    var column = false
    var time = Time.off
    var seconds = false
    var alignment = Alignment.leading
    var brackets = true
    /// the width of the nick column
    static let nickWidth: CGFloat = 96

    var timeWidth: CGFloat { seconds ? 58 : 40 }

    func platformFont(bold: Bool = false, italic: Bool = false, mono: Bool = false) -> PlatformFont {
        TextFont.platformFont(kind: kind, size: size, bold: bold, italic: italic, mono: mono)
    }

    var textAlignment: TextAlignment {
        switch alignment {
        case .center: return .center
        case .trailing: return .trailing
        default: return .leading
        }
    }

    var frameAlignment: SwiftUI.Alignment {
        switch alignment {
        case .center: return .center
        case .trailing: return .trailing
        default: return .leading
        }
    }
}

/// Justified text: SwiftUI cannot, so UIKit or AppKit draws it (selectable, links work).
#if os(macOS)
    struct JustifiedText: NSViewRepresentable {
        let text: NSAttributedString
        let spacing: Double

        func makeNSView(context: Context) -> NSTextView {
            let v = NSTextView()
            v.isEditable = false
            v.isSelectable = true
            v.drawsBackground = false
            v.textContainerInset = .zero
            v.textContainer?.lineFragmentPadding = 0
            v.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            return v
        }

        func updateNSView(_ v: NSTextView, context: Context) {
            v.textStorage?.setAttributedString(JustifiedText.justified(text, spacing))
        }

        func sizeThatFits(_ proposal: ProposedViewSize, nsView v: NSTextView, context: Context) -> CGSize? {
            let w = proposal.width ?? 320
            guard let box = v.textContainer, let layout = v.layoutManager else { return nil }
            box.containerSize = CGSize(width: w, height: .greatestFiniteMagnitude)
            layout.ensureLayout(for: box)
            return CGSize(width: w, height: ceil(layout.usedRect(for: box).height))
        }
    }
#else
struct JustifiedText: UIViewRepresentable {
    let text: NSAttributedString
    let spacing: Double

    func makeUIView(context: Context) -> UITextView {
        let v = UITextView()
        v.isEditable = false
        v.isScrollEnabled = false
        v.backgroundColor = .clear
        v.textContainerInset = .zero
        v.textContainer.lineFragmentPadding = 0
        v.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return v
    }

    func updateUIView(_ v: UITextView, context: Context) {
        v.attributedText = JustifiedText.justified(text, spacing)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView v: UITextView, context: Context) -> CGSize? {
        let w = proposal.width ?? 320
        let h = v.sizeThatFits(CGSize(width: w, height: .greatestFiniteMagnitude)).height
        return CGSize(width: w, height: ceil(h))
    }
}
#endif

extension JustifiedText {
    static func justified(_ text: NSAttributedString, _ spacing: Double) -> NSAttributedString {
        let s = NSMutableAttributedString(attributedString: text)
        let p = NSMutableParagraphStyle()
        p.alignment = .justified
        p.lineSpacing = spacing
        s.addAttribute(.paragraphStyle, value: p, range: NSRange(location: 0, length: s.length))
        return s
    }
}
