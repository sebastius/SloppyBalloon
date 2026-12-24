// The user's language: the core's translations (core/i18n), picked by the "language" setting
// or else by the system's language.
import BalloonCore
import Foundation

enum I18n {
    nonisolated(unsafe) private(set) static var language = "en"
    nonisolated(unsafe) private static var table: [String: String] = [:]

    /// setting: "auto" (the system's), "en", "nl", ...
    static func set(_ setting: String) {
        let code =
            setting.isEmpty || setting == "auto"
            ? (Locale.preferredLanguages.first ?? "en") : setting
        language = languageOf(code: code)
        table = (AppStrings.tables[language] ?? [:]).merging(translations(language: language)) { _, core in core }
    }

    static func tr(_ text: String) -> String { table[text] ?? text }
}

func tr(_ text: String) -> String { I18n.tr(text) }

/// tr(text) with {name} filled in.
func trf(_ text: String, _ values: [String: String]) -> String {
    var t = tr(text)
    for (k, v) in values { t = t.replacingOccurrences(of: "{\(k)}", with: v) }
    return t
}
