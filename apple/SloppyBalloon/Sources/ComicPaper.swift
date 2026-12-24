// The comic's paper, as the Linux app has it (app/src/theme.rs): paper, ink and name tags,
// the page around the panels, and the same for a dark comic.
import BalloonCore
import SwiftUI

struct ComicPaper {
    let key: String
    let name: String
    let paper: [Double]
    let ink: [Double]
    let tag: [Double]
    let pageLight: [Double]
    let pageDark: [Double]
    let darkPaper: [Double]
    let darkInk: [Double]
    let darkTag: [Double]

    static let all = [
        ComicPaper(
            key: "classic", name: "Classic (white paper)",
            paper: [1.0, 1.0, 1.0], ink: [0.0, 0.0, 0.0], tag: [0.35, 0.35, 0.35],
            pageLight: [0.92, 0.92, 0.92], pageDark: [0.14, 0.14, 0.15],
            darkPaper: [0.13, 0.13, 0.14], darkInk: [0.87, 0.87, 0.85], darkTag: [0.62, 0.62, 0.62]),
        ComicPaper(
            key: "newsprint", name: "Newsprint",
            paper: [0.96, 0.95, 0.91], ink: [0.13, 0.12, 0.11], tag: [0.4, 0.38, 0.35],
            pageLight: [0.85, 0.84, 0.8], pageDark: [0.16, 0.15, 0.14],
            darkPaper: [0.15, 0.14, 0.13], darkInk: [0.88, 0.86, 0.8], darkTag: [0.62, 0.6, 0.56]),
        ComicPaper(
            key: "sepia", name: "Sepia",
            paper: [0.99, 0.95, 0.85], ink: [0.2, 0.13, 0.07], tag: [0.45, 0.33, 0.2],
            pageLight: [0.89, 0.83, 0.71], pageDark: [0.18, 0.15, 0.11],
            darkPaper: [0.17, 0.13, 0.09], darkInk: [0.93, 0.84, 0.68], darkTag: [0.68, 0.56, 0.42]),
        ComicPaper(
            key: "blueprint", name: "Cool blue",
            paper: [0.95, 0.97, 1.0], ink: [0.05, 0.1, 0.25], tag: [0.2, 0.3, 0.5],
            pageLight: [0.82, 0.87, 0.95], pageDark: [0.1, 0.13, 0.2],
            darkPaper: [0.08, 0.11, 0.18], darkInk: [0.84, 0.89, 0.98], darkTag: [0.55, 0.64, 0.8]),
    ]

    static func named(_ key: String) -> ComicPaper { all.first { $0.key == key } ?? all[0] }

    func theme(dark: Bool) -> ComicTheme {
        dark
            ? ComicTheme(ink: darkInk, paper: darkPaper, tag: darkTag, invert: true)
            : ComicTheme(ink: ink, paper: paper, tag: tag, invert: false)
    }

    func page(dark: Bool) -> Color {
        let c = dark ? pageDark : pageLight
        return Color(red: c[0], green: c[1], blue: c[2])
    }

    func paperColor(dark: Bool) -> Color {
        let c = dark ? darkPaper : paper
        return Color(red: c[0], green: c[1], blue: c[2])
    }
}

extension AppModel {
    var comicPaper: ComicPaper { ComicPaper.named(string("comic_theme")) }

    /// Whether the comic is dark: always, never, or as the system (scheme) is.
    func comicDark(_ scheme: ColorScheme) -> Bool {
        switch string("comic_dark") {
        case "dark": return true
        case "light": return false
        default: return scheme == .dark
        }
    }
}
