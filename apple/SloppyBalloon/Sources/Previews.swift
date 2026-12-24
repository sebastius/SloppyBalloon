// Pictures and link previews, as the Linux app has them: the core fetches them (with size
// limits), here they are kept, as images for the text and as the core's pictures for comic
// panels. Linked pictures and page cards are off by default (fetching a link tells its site
// that you saw it); a Matrix message's own picture comes through the account's own server,
// so it is always shown.
import BalloonCore
import SwiftUI
import UIKit

/// What a preview shows.
struct Loaded {
    var imageOnly: Bool
    var title = ""
    var description = ""
    var site = ""
    var image: UIImage?
    /// the picture for a comic panel (RGBA)
    var picture: BalloonCore.Picture?
}

/// The file in a Matrix message, as a link: balloon-media:<buffer>/<msgid>.
enum Media {
    static let prefix = "balloon-media:"

    static func url(_ buffer: UInt64, _ msgid: String) -> String { "\(prefix)\(buffer)/\(msgid)" }

    static func of(_ url: String) -> (UInt64, String)? {
        guard url.hasPrefix(prefix) else { return nil }
        let rest = url.dropFirst(prefix.count)
        guard let slash = rest.firstIndex(of: "/"), let b = UInt64(rest[..<slash]) else { return nil }
        return (b, String(rest[rest.index(after: slash)...]))
    }

    /// A Matrix message with a picture to show: an image, or a video with a small picture.
    static func shows(_ line: Line) -> Bool {
        line.code == "media" && !line.msgid.isEmpty && ["image", "video"].contains(line.tags["media"] ?? "")
    }
}

final class PreviewToMain: PreviewListener, @unchecked Sendable {
    let f: @MainActor (String, BalloonCore.Preview?) -> Void
    init(_ f: @escaping @MainActor (String, BalloonCore.Preview?) -> Void) { self.f = f }
    func onPreview(url: String, want: PreviewKind, preview: BalloonCore.Preview?) {
        DispatchQueue.main.async { self.f(url, preview) }
    }
}

extension AppModel {
    /// The preview of url, asked for if it is not there yet (nil: none, or not yet).
    func preview(_ url: String, link: Bool = false) -> Loaded? {
        if let p = previews[url] { return p }
        if previewsAsked.contains(url) { return nil }
        previewsAsked.insert(url)
        if let (buffer, msgid) = Media.of(url) {
            if case .matrix(let a) = backend(ofBuffer: buffer)?.1 {
                a.fetchMedia(buffer: buffer, msgid: msgid, preview: true)
            }
        } else {
            fetchPreview(
                url: url, want: link ? .link : .image,
                listener: PreviewToMain { [weak self] u, p in self?.gotPreview(u, p) })
        }
        return nil
    }

    /// Whether a preview of url is still on its way.
    func previewPending(_ url: String) -> Bool { previews[url] == nil && previewsAsked.contains(url) }

    func gotPreview(_ url: String, _ p: BalloonCore.Preview?) {
        guard let p else {
            previews[url] = Loaded(imageOnly: true)
            return
        }
        let img = p.image.flatMap { UIImage(data: Data($0)) }.map(Self.thumb)
        previews[url] = Loaded(
            imageOnly: p.kind == .image, title: p.title, description: p.description, site: p.site,
            image: img, picture: img.flatMap(Self.picture))
    }

    func gotMedia(_ url: String, _ data: Data?) {
        gotPreview(url, data.map { BalloonCore.Preview(kind: .image, title: "", description: "", site: "", image: Data($0)) })
    }

    /// Settings for pictures and previews changed: the comics again.
    func previewsChanged() {
        for c in allComics { c.replay(self) }
    }

    /// The image links in text (at most three), as the core's comic::text finds them.
    static func imageLinks(_ text: String) -> [String] {
        let exts = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp"]
        return links(text).filter { u in
            let path = URL(string: u)?.path.lowercased() ?? ""
            return exts.contains { path.hasSuffix($0) }
        }.prefix(3).map { $0 }
    }

    static func links(_ text: String) -> [String] {
        guard let d = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue) else { return [] }
        let plain = strip(text: text)
        return d.matches(in: plain, range: NSRange(plain.startIndex..., in: plain)).compactMap { m in
            guard let u = m.url, ["http", "https"].contains(u.scheme?.lowercased() ?? "") else { return nil }
            return u.absoluteString
        }
    }

    /// At most 1024 on its longest side.
    static func thumb(_ img: UIImage) -> UIImage {
        let side = max(img.size.width, img.size.height)
        guard side > 1024 else { return img }
        let k = 1024 / side
        let size = CGSize(width: (img.size.width * k).rounded(), height: (img.size.height * k).rounded())
        let f = UIGraphicsImageRendererFormat()
        f.scale = 1
        return UIGraphicsImageRenderer(size: size, format: f).image { _ in img.draw(in: CGRect(origin: .zero, size: size)) }
    }

    /// An image as the core's picture: RGBA, not premultiplied.
    static func picture(_ img: UIImage) -> BalloonCore.Picture? {
        guard let cg = img.cgImage else { return nil }
        let (w, h) = (cg.width, cg.height)
        var rgba = [UInt8](repeating: 0, count: w * h * 4)
        let ok = rgba.withUnsafeMutableBytes { buf -> Bool in
            guard
                let ctx = CGContext(
                    data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                    space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return false }
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        guard ok else { return nil }
        // undo the premultiplying
        for i in stride(from: 0, to: rgba.count, by: 4) {
            let a = Int(rgba[i + 3])
            if a > 0 && a < 255 {
                for c in 0..<3 { rgba[i + c] = UInt8(min(255, Int(rgba[i + c]) * 255 / a)) }
            }
        }
        return BalloonCore.Picture(width: UInt32(w), height: UInt32(h), rgba: Data(rgba))
    }
}

/// Under a line: its pictures, and a card for a linked page.
struct LinePreviews: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let buffer: UInt64
    let line: Line

    var body: some View {
        let urls = wanted
        if !urls.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(urls, id: \.0) { url, link in
                    if let p = model.preview(url, link: link) {
                        card(url, p)
                    } else if model.previewPending(url) {
                        ProgressView().frame(width: 60, height: 40)
                    }
                }
            }
            .padding(.leading, model.bool("show_timestamps") ? 44 : 0)
        }
    }

    /// (url, a page's card) to show under the line.
    private var wanted: [(String, Bool)] {
        if Media.shows(line) { return [(Media.url(buffer, line.msgid), false)] }
        guard model.isTalk(line), !line.deleted else { return [] }
        var out: [(String, Bool)] = []
        if model.bool("image_previews") { out += AppModel.imageLinks(line.text).map { ($0, false) } }
        if model.bool("link_previews"),
            let first = AppModel.links(line.text).first(where: { u in !out.contains { $0.0 == u } })
        {
            out.append((first, true))
        }
        return out
    }

    @ViewBuilder
    private func card(_ url: String, _ p: Loaded) -> some View {
        if p.imageOnly, let img = p.image {
            Image(uiImage: img).resizable().scaledToFit()
                .frame(maxWidth: 260, maxHeight: 200, alignment: .leading)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .onTapGesture { if let u = URL(string: url), u.scheme != nil, !url.hasPrefix(Media.prefix) { openURL(u) } }
        } else if !p.imageOnly, !p.title.isEmpty || p.image != nil {
            Button {
                if let u = URL(string: url) { openURL(u) }
            } label: {
                HStack(alignment: .top, spacing: 8) {
                    if let img = p.image {
                        Image(uiImage: img).resizable().scaledToFill().frame(width: 56, height: 56).clipped()
                            .clipShape(RoundedRectangle(cornerRadius: 6))
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(p.site).font(.caption).foregroundStyle(.secondary)
                        Text(p.title).font(.subheadline.weight(.semibold)).lineLimit(2)
                        if !p.description.isEmpty { Text(p.description).font(.caption).lineLimit(2).foregroundStyle(.secondary) }
                    }
                }
                .padding(8)
                .frame(maxWidth: 320, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 10).fill(Color.secondary.opacity(0.1)))
            }
            .buttonStyle(.plain)
        }
    }
}
