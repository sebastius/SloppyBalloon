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

    static func font(kind: String, size: Double) -> Font {
        let base = size > 0 ? size : UIFont.preferredFont(forTextStyle: .body).pointSize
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
        TextLayout(font: textFont, spacing: double("apple_line_spacing"), column: string("apple_text_align") == "column")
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
    var font = Font.body
    var spacing = 0.0
    var column = false
    /// the width of the nick column
    static let nickWidth: CGFloat = 96
}
