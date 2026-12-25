// What differs between the iPhone (UIKit) and the Mac (AppKit), in one place: pictures,
// colours and fonts, the clipboard, whether the app is in front, and the SwiftUI modifiers
// only one of them has.
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

#if os(macOS)
    import AppKit
    typealias PlatformImage = NSImage
    typealias PlatformColor = NSColor
    typealias PlatformFont = NSFont
#else
    import UIKit
    typealias PlatformImage = UIImage
    typealias PlatformColor = UIColor
    typealias PlatformFont = UIFont
#endif

extension PlatformImage {
    /// The picture as Core Graphics has it.
    var cg: CGImage? {
        #if os(macOS)
            cgImage(forProposedRect: nil, context: nil, hints: nil)
        #else
            cgImage
        #endif
    }

    static func of(_ cg: CGImage) -> PlatformImage {
        #if os(macOS)
            NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
        #else
            UIImage(cgImage: cg)
        #endif
    }
}

extension Image {
    init(platform img: PlatformImage) {
        #if os(macOS)
            self.init(nsImage: img)
        #else
            self.init(uiImage: img)
        #endif
    }
}

enum Pictures {
    /// Draw into a new picture of w x h pixels (y up, as Core Graphics draws).
    static func draw(_ w: Int, _ h: Int, _ paint: (CGContext) -> Void) -> CGImage? {
        guard
            let ctx = CGContext(
                data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return nil }
        ctx.interpolationQuality = .high
        paint(ctx)
        return ctx.makeImage()
    }

    /// A picture file as it should stand, its EXIF orientation applied (UIImage's cgImage
    /// leaves that out: a phone's photo came sideways), at most maxSide on its longest side.
    static func upright(_ data: Data, maxSide: Int = .max) -> CGImage? {
        guard let src = CGImageSourceCreateWithData(data as CFData, nil),
            let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any],
            let w = props[kCGImagePropertyPixelWidth] as? Int, let h = props[kCGImagePropertyPixelHeight] as? Int
        else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: min(maxSide, max(w, h)),
        ]
        return CGImageSourceCreateThumbnailAtIndex(src, 0, options as CFDictionary)
    }

    /// A picture as a file of type (JPEG, PNG).
    static func data(_ img: CGImage, _ type: UTType, quality: Double = 0.9) -> Data? {
        let out = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(out, type.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dest, img, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
        return CGImageDestinationFinalize(dest) ? out as Data : nil
    }
}

enum Clipboard {
    static func copy(_ text: String) {
        #if os(macOS)
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        #else
            UIPasteboard.general.string = text
        #endif
    }
}

enum Feedback {
    /// A small tap in the hand (the iPhone; the Mac has none).
    static func tap() {
        #if os(iOS)
            UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        #endif
    }
}

enum AppState {
    /// Whether the app is in front, so the user sees what comes in.
    @MainActor static var active: Bool {
        #if os(macOS)
            NSApplication.shared.isActive
        #else
            UIApplication.shared.applicationState == .active
        #endif
    }

    /// What the device is called, for the Matrix device list.
    @MainActor static var deviceModel: String {
        #if os(macOS)
            "Mac"
        #else
            UIDevice.current.model
        #endif
    }
}

extension ToolbarItemPlacement {
    /// The left of the bar on the iPhone, the start of the window's toolbar on the Mac.
    static var barLeading: ToolbarItemPlacement {
        #if os(macOS)
            .navigation
        #else
            .topBarLeading
        #endif
    }

    static var barTrailing: ToolbarItemPlacement {
        #if os(macOS)
            .primaryAction
        #else
            .topBarTrailing
        #endif
    }
}

/// The kinds of keyboard a field asks for (the iPhone's; the Mac has one).
enum Keys {
    case url, number, plain
}

extension View {
    /// A small title in the bar (the iPhone; on the Mac a window's title is small).
    func inlineTitle() -> some View {
        #if os(macOS)
            self
        #else
            navigationBarTitleDisplayMode(.inline)
        #endif
    }

    /// For names, addresses and commands: no capitals and no corrections.
    func plainTyping() -> some View {
        #if os(macOS)
            autocorrectionDisabled()
        #else
            textInputAutocapitalization(.never).autocorrectionDisabled()
        #endif
    }

    /// Sentences start with a capital, unless the line is a command.
    func sentences(_ on: Bool) -> some View {
        #if os(macOS)
            self
        #else
            textInputAutocapitalization(on ? .sentences : .never)
        #endif
    }

    func keys(_ k: Keys) -> some View {
        #if os(macOS)
            self
        #else
            keyboardType(k == .url ? .URL : k == .number ? .numberPad : .default)
        #endif
    }

    /// A sheet on the Mac needs a size of its own; on the iPhone it has the screen's.
    func sheetSize(width: CGFloat = 520, height: CGFloat = 560) -> some View {
        #if os(macOS)
            frame(minWidth: width, idealWidth: width, minHeight: height, idealHeight: height)
        #else
            self
        #endif
    }
}

extension AttributedString {
    /// The same attributes for UIKit or AppKit (justified text is drawn by them).
    mutating func platformFont(_ f: PlatformFont) {
        #if os(macOS)
            self.appKit.font = f
        #else
            self.uiKit.font = f
        #endif
    }

    mutating func platformColor(_ c: Color) {
        #if os(macOS)
            self.appKit.foregroundColor = NSColor(c)
        #else
            self.uiKit.foregroundColor = UIColor(c)
        #endif
    }

    mutating func platformBackground(_ c: Color) {
        #if os(macOS)
            self.appKit.backgroundColor = NSColor(c)
        #else
            self.uiKit.backgroundColor = UIColor(c)
        #endif
    }

    mutating func platformUnderline() {
        #if os(macOS)
            self.appKit.underlineStyle = .single
        #else
            self.uiKit.underlineStyle = .single
        #endif
    }

    mutating func platformStrike() {
        #if os(macOS)
            self.appKit.strikethroughStyle = .single
        #else
            self.uiKit.strikethroughStyle = .single
        #endif
    }

    /// As an NSAttributedString with the platform's attributes.
    var platform: NSAttributedString {
        #if os(macOS)
            (try? NSAttributedString(self, including: \.appKit)) ?? NSAttributedString(string: String(characters))
        #else
            (try? NSAttributedString(self, including: \.uiKit)) ?? NSAttributedString(string: String(characters))
        #endif
    }
}

/// A password, hidden, with an eye to show it while typing.
struct PasswordField: View {
    let label: String
    @Binding var text: String
    @State private var shown = false

    init(_ label: String, text: Binding<String>) {
        self.label = label
        _text = text
    }

    var body: some View {
        HStack {
            Group {
                if shown {
                    TextField(label, text: $text).plainTyping()
                } else {
                    SecureField(label, text: $text)
                }
            }
            Button { shown.toggle() } label: {
                Image(systemName: shown ? "eye.slash" : "eye").foregroundStyle(.secondary)
            }
            .buttonStyle(.borderless)
            .accessibilityLabel(shown ? tr("Hide Password") : tr("Show Password"))
        }
    }
}

extension View {
    /// Forms as the system's settings have them: on the Mac labels on the left, fields on the
    /// right, in groups.
    func appForm() -> some View {
        formStyle(.grouped)
    }
}
