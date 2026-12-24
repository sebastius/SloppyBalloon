// The networks and their buffers: the server window, then channels and conversations,
// Matrix rooms in their groups (spaces, rooms, people, invites).
import BalloonCore
import SwiftUI

struct BufferList: View {
    @Environment(AppModel.self) private var model
    @Binding var addingNetwork: Bool
    @Binding var showingSettings: Bool
    @State private var editing: String?
    @State private var removing: String?
    @State private var findingRooms: String?
    @State private var showingMentions = false
    @State private var listingChannels: UInt64?

    var body: some View {
        @Bindable var model = model
        List(selection: $model.selected) {
            ForEach(sortedNets) { net in
                Section {
                    ForEach(buffers(of: net)) { buf in
                        BufferRow(buf: buf, server: buf.info.kind == .server)
                            .tag(buf.id)
                            .contextMenu {
                                if buf.info.kind != .server {
                                    Button(tr("Close"), systemImage: "xmark", role: .destructive) { model.close(buf.id) }
                                }
                            }
                    }
                } header: {
                    NetHeader(net: net)
                        .contextMenu {
                            Button(tr("Edit Network…"), systemImage: "pencil") { editing = net.configId }
                            if model.matrix(net.configId) != nil {
                                Button(tr("Find a Room…"), systemImage: "magnifyingglass") { findingRooms = net.configId }
                            }
                            if model.canListChannels(net.id) {
                                Button(tr("Channels…"), systemImage: "list.bullet") { listingChannels = net.id }
                            }
                            Button(tr("Remove Network…"), systemImage: "trash", role: .destructive) { removing = net.configId }
                        }
                }
            }
        }
        .navigationTitle(tr("Sloppy Balloon"))
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                Button { showingMentions = true } label: {
                    Image(systemName: model.mentionsUnseen > 0 ? "bell.badge" : "bell")
                }
                .accessibilityLabel(tr("Mentions"))
            }
            ToolbarItem(placement: .primaryAction) {
                Menu {
                    Button(tr("Add Network…"), systemImage: "plus") { addingNetwork = true }
                    ForEach(model.matrixAccounts(), id: \.0) { id, name in
                        Button(trf("Find a Room on {name}…", ["name": name]), systemImage: "magnifyingglass") { findingRooms = id }
                    }
                    Divider()
                    Button(tr("Settings"), systemImage: "gear") { showingSettings = true }
                } label: {
                    Image(systemName: "ellipsis.circle")
                }
            }
        }
        .sheet(isPresented: $showingMentions) { MentionsView() }
        .sheet(item: Binding(get: { listingChannels.map { Ident(id: "\($0)") } }, set: { listingChannels = $0.flatMap { UInt64($0.id) } })) { n in
            ChannelList(network: UInt64(n.id) ?? 0)
        }
        .sheet(item: Binding(get: { editing.map(Ident.init) }, set: { editing = $0?.id })) { e in
            NetworkForm(configId: e.id)
        }
        .sheet(item: Binding(get: { findingRooms.map(Ident.init) }, set: { findingRooms = $0?.id })) { e in
            FindRoom(configId: e.id)
        }
        .confirmationDialog(
            tr("Remove this network?"), isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            titleVisibility: .visible
        ) {
            Button(tr("Remove"), role: .destructive) {
                if let id = removing { model.removeNetwork(id) }
            }
        } message: {
            Text(tr("Its settings, passwords and keys on this device go away."))
        }
    }

    private var sortedNets: [Net] {
        model.nets.values.sorted { $0.info.id < $1.info.id }
    }

    /// The server window first, then by group and name.
    private func buffers(of net: Net) -> [Buf] {
        model.bufs.values.filter { $0.info.network == net.id }.sorted { a, b in
            if (a.info.kind == .server) != (b.info.kind == .server) { return a.info.kind == .server }
            if a.info.group != b.info.group { return a.info.group < b.info.group }
            return a.name.lowercased() < b.name.lowercased()
        }
    }
}

struct Ident: Identifiable {
    let id: String
}

struct NetHeader: View {
    let net: Net

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(net.info.name)
            if let s = status, !s.isEmpty {
                Text(s).font(.caption).foregroundStyle(net.error ? .red : .secondary).textCase(nil)
            }
        }
    }

    private var status: String? {
        if !net.status.isEmpty { return net.status }
        let w = statusWords(status: net.info.status, language: I18n.language)
        return w.connected ? nil : w.text
    }
}

struct BufferRow: View {
    let buf: Buf
    let server: Bool

    var body: some View {
        HStack {
            Image(systemName: icon).foregroundStyle(.secondary)
            Text(server ? tr("Server") : buf.name)
                .fontWeight(buf.unread > 0 && buf.info.muted != true ? .semibold : .regular)
                .foregroundStyle(buf.info.joined || buf.info.kind != .channel ? .primary : .secondary)
                .lineLimit(1)
            Spacer()
            if buf.highlights > 0 {
                Badge(count: buf.highlights, tint: .red)
            } else if buf.unread > 0, buf.info.muted != true {
                Badge(count: buf.unread, tint: .secondary)
            }
        }
    }

    private var icon: String {
        if server { return "server.rack" }
        if buf.info.group == "invites" { return "envelope" }
        switch buf.info.kind {
        case .query: return "person"
        default: return buf.info.encrypted ? "lock" : "number"
        }
    }
}

struct Badge: View {
    let count: UInt32
    let tint: Color

    var body: some View {
        Text("\(count)")
            .font(.caption2.weight(.semibold))
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(Capsule().fill(tint.opacity(0.2)))
    }
}
