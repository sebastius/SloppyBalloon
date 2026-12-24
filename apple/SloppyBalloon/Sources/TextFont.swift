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
    static let sizes: [Double] = [0, 13, 15, 17, 19, 21, 24]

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
}

extension Line {
    /// A line to show the font with, in the settings.
    static let sample = Line(
        id: 0, time: 0, kind: .privmsg, nick: "alice", text: "", own: false, highlight: false, history: false,
        code: "", args: [], tags: [:], msgid: "", edited: false, deleted: false, reply: nil, reactions: [],
        threadReplies: 0)
}
