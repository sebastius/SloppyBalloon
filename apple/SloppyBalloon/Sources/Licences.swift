// The licences: the app's own, the works it includes (the Comic Chat art, the font, the
// hyphenation patterns) and the libraries in the core, as the files in the app have them.
import SwiftUI

struct LicencesView: View {
    var body: some View {
        List {
            NavigationLink(tr("Sloppy Balloon")) {
                LicenceText(title: tr("Sloppy Balloon"), file: "LICENSE")
            }
            NavigationLink(tr("Art, Font and Other Works")) {
                LicenceText(title: tr("Art, Font and Other Works"), file: "THIRD_PARTY_NOTICES.md")
            }
            NavigationLink(tr("Libraries")) {
                LicenceText(title: tr("Libraries"), file: "licences/dependencies.txt")
            }
        }
        .navigationTitle(tr("Licences"))
        .inlineTitle()
    }
}

/// A licence file from the app, in parts (the libraries' file is long).
struct LicenceText: View {
    let title: String
    let file: String
    @State private var parts: [(title: String, text: String)] = []

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 18) {
                ForEach(parts.indices, id: \.self) { i in
                    VStack(alignment: .leading, spacing: 6) {
                        Text(parts[i].title).font(.headline)
                        Text(parts[i].text).font(.footnote)
                    }
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding()
        }
        .navigationTitle(title)
        .inlineTitle()
        .task { parts = Self.parts(of: file) }
    }

    /// The file, cut where a licence or a section starts: its first line the title, its
    /// paragraphs on one line each (the files are wrapped for a terminal, not a phone).
    static func parts(of file: String) -> [(title: String, text: String)] {
        guard let url = Bundle.main.resourceURL?.appendingPathComponent(file),
            let text = try? String(contentsOf: url, encoding: .utf8)
        else { return [("", tr("The licence file is missing from the app."))] }
        var parts: [[String]] = [[]]
        for line in text.components(separatedBy: "\n") {
            if line.hasPrefix("-----") || line.hasPrefix("## ") {
                if !parts[parts.count - 1].isEmpty { parts.append([]) }
                if line.hasPrefix("-") { continue }
            }
            // underlines of a title
            if line.hasPrefix("===") { continue }
            parts[parts.count - 1].append(line)
        }
        return parts.compactMap { lines in
            let lines = Array(lines.drop { $0.trimmingCharacters(in: .whitespaces).isEmpty })
            guard let first = lines.first else { return nil }
            let title = first.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "#", with: "")
                .trimmingCharacters(in: .whitespaces)
            return (title, paragraphs(lines.dropFirst()))
        }
    }

    /// Lines joined into paragraphs; a list item or an empty line starts a new one.
    static func paragraphs(_ lines: ArraySlice<String>) -> String {
        var out: [String] = []
        var para = ""
        for raw in lines {
            let line = raw.trimmingCharacters(in: .whitespaces)
            let item = line.hasPrefix("- ") || line.hasPrefix("* ") || line.first.map { "(0123456789".contains($0) } == true
            if line.isEmpty || item, !para.isEmpty {
                out.append(para)
                para = ""
            }
            if !line.isEmpty { para += para.isEmpty ? line : " " + line }
        }
        if !para.isEmpty { out.append(para) }
        return out.joined(separator: "\n\n")
    }
}
