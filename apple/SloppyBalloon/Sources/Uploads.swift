// Sending a photo or a file, as the Linux app does: ask first, say where it goes and who can
// open it, and take out where a photo was taken. Matrix sends it to the room through the
// account's own server (encrypted in an encrypted room); The Lounge takes it with its own
// uploader; plain IRC puts it on a public file host and the link in the message line.
import BalloonCore
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// A file the user picked, to offer.
struct Picked: Identifiable {
    let id = UUID()
    var name: String
    var mime: String
    var data: Data
}

/// Hears once how an upload went, on the main queue.
final class Uploaded: UploadListener, @unchecked Sendable {
    let done: @MainActor (UploadResult) -> Void
    init(_ done: @escaping @MainActor (UploadResult) -> Void) { self.done = done }
    func onUpload(result: UploadResult) { DispatchQueue.main.async { self.done(result) } }
}

extension AppModel {
    /// Where a file sent in buffer goes, in words, and whether it goes to the room itself.
    func uploadDestination(_ buffer: UInt64) -> (words: String, room: Bool, encrypted: Bool) {
        switch backend(ofBuffer: buffer)?.1 {
        case .matrix: return ("", true, bufs[buffer]?.info.encrypted ?? false)
        case .lounge(let a) where a.takesUploads(): return (tr("your The Lounge server"), false, false)
        default: return (string("upload_host") == "litterbox" ? "Litterbox" : "catbox.moe", false, false)
        }
    }

    /// Send or upload a file; linked: the link to put in the message line (not for Matrix).
    func send(_ file: Picked, in buffer: UInt64, linked: @escaping @MainActor (String) -> Void) {
        let listener = Uploaded { [weak self] r in
            if case .done(let url) = r { linked(url) } else { self?.alert = trf("Sending {name} failed: {e}", ["name": file.name, "e": Self.uploadError(r)]) }
        }
        switch backend(ofBuffer: buffer)?.1 {
        case .matrix(let a):
            a.sendFile(buffer: buffer, name: file.name, mime: file.mime, data: file.data)
        case .lounge(let a) where a.takesUploads():
            a.upload(name: file.name, contentType: file.mime, data: file.data, listener: listener)
        default:
            let host = string("upload_host") == "litterbox" ? "litterbox" : "catbox"
            let time = string("litterbox_time").isEmpty ? "24h" : string("litterbox_time")
            uploadToHost(
                host: host, litterboxTime: time, name: file.name, contentType: file.mime, data: file.data,
                listener: listener)
        }
    }

    static func uploadError(_ r: UploadResult) -> String {
        switch r {
        case .done: return ""
        case .notNow: return tr("The Lounge does not take uploads right now")
        case .tooLarge(let max):
            return tr("The file is larger than The Lounge allows ({mb:.1f} MB)")
                .replacingOccurrences(of: "{mb:.1f}", with: String(format: "%.1f", Double(max) / 1_048_576))
        case .noAnswer: return tr("The Lounge did not answer")
        case .failed(let status, let message):
            if !message.isEmpty { return message }
            return status > 0 ? trf("the server answered {code}", ["code": "\(status)"]) : tr("the server could not be reached")
        }
    }
}

/// The paperclip: a photo from the library, or a file.
struct AttachButton: View {
    @Binding var picked: Picked?
    @State private var photo: PhotosPickerItem?
    @State private var choosingFile = false
    @State private var choosingPhoto = false

    var body: some View {
        Menu {
            Button(tr("Photo or Video…"), systemImage: "photo") { choosingPhoto = true }
            Button(tr("File…"), systemImage: "doc") { choosingFile = true }
        } label: {
            Image(systemName: "paperclip")
                .font(.title3)
                .frame(width: 40, height: 40)
                .modifier(Glass(shape: Circle()))
        }
        .menuIndicator(.hidden)
        .buttonStyle(.plain)
        .accessibilityLabel(tr("Send a File"))
        .photosPicker(isPresented: $choosingPhoto, selection: $photo, matching: .any(of: [.images, .videos]))
        .fileImporter(isPresented: $choosingFile, allowedContentTypes: [.item]) { result in
            guard case .success(let url) = result else { return }
            let open = url.startAccessingSecurityScopedResource()
            defer { if open { url.stopAccessingSecurityScopedResource() } }
            guard let data = try? Data(contentsOf: url) else { return }
            let type = UTType(filenameExtension: url.pathExtension)
            picked = Picked(name: url.lastPathComponent, mime: type?.preferredMIMEType ?? "application/octet-stream", data: data)
        }
        .onChange(of: photo) { _, item in
            guard let item else { return }
            photo = nil
            Task { picked = await Self.load(item) }
        }
    }

    /// A photo as others can open it: HEIC becomes JPEG (which also leaves out where it was
    /// taken); other pictures and videos as they are.
    static func load(_ item: PhotosPickerItem) async -> Picked? {
        guard let data = try? await item.loadTransferable(type: Data.self) else { return nil }
        let type = item.supportedContentTypes.first ?? .data
        let stamp = Date().formatted(.iso8601.year().month().day().time(includingFractionalSeconds: false))
            .replacingOccurrences(of: ":", with: "")
        if type.conforms(to: .heic) || type.conforms(to: .heif),
            let jpeg = PlatformImage(data: data)?.cg.flatMap({ Pictures.data($0, .jpeg) })
        {
            return Picked(name: "photo-\(stamp).jpg", mime: "image/jpeg", data: jpeg)
        }
        let ext = type.preferredFilenameExtension ?? "bin"
        let kind = type.conforms(to: .movie) ? "video" : "photo"
        return Picked(name: "\(kind)-\(stamp).\(ext)", mime: type.preferredMIMEType ?? "application/octet-stream", data: data)
    }
}

/// Ask first: where the file goes, and who can open it.
struct UploadOffer: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let buffer: UInt64
    let file: Picked
    let linked: (String) -> Void
    @State private var stripLocation = true

    var body: some View {
        let dest = model.uploadDestination(buffer)
        let hasLocation = BalloonCore.hasLocation(data: file.data)
        NavigationStack {
            Form {
                if file.mime.hasPrefix("image/"), let img = PlatformImage(data: file.data) {
                    Image(platform: img).resizable().scaledToFit().frame(maxHeight: 220).frame(maxWidth: .infinity)
                }
                Section {
                    Text(words(dest))
                    if hasLocation {
                        Toggle(tr("Remove the location where the photo was taken"), isOn: $stripLocation)
                    }
                }
            }
            .appForm()
            .navigationTitle(trf("Send {name}?", ["name": file.name]))
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(dest.room ? tr("Send") : tr("Upload")) {
                        var f = file
                        if hasLocation, stripLocation { f.data = BalloonCore.withoutLocation(data: f.data) }
                        model.send(f, in: buffer, linked: linked)
                        dismiss()
                    }
                }
            }
        }
        .presentationDetents([.medium, .large])
    }

    private func words(_ dest: (words: String, room: Bool, encrypted: Bool)) -> String {
        let size = ByteCountFormatter.string(fromByteCount: Int64(file.data.count), countStyle: .file)
        if dest.room && dest.encrypted {
            return trf("{size}. It is sent to the room through your Matrix server, encrypted: only the people in the room can open it.", ["size": size])
        }
        if dest.room {
            return trf("{size}. It is sent to the room through your Matrix server. The room is not encrypted: the server and the people in the room can open it.", ["size": size])
        }
        return trf("{size}. It is uploaded to {dest}; anyone with the link can open it. The link is put in your message line, so you can add text before you send it.", ["size": size, "dest": dest.words])
    }
}
