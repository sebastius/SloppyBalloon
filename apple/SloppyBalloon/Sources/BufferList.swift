// The networks and their buffers: the server window, then channels and conversations,
// Matrix rooms in their groups (spaces, rooms, people, invites).
import BalloonCore
import SwiftUI

struct BufferList: View {
    @Environment(AppModel.self) private var model
    @Environment(Pane.self) private var pane
    @Binding var addingNetwork: Bool
    @Binding var showingSettings: Bool
    @State private var editing: String?
    @State private var removing: String?
    @State private var findingRooms: String?
    @State private var listingChannels: UInt64?
    @State private var ignoring: UInt64?
    /// in a panel over the conversation (on a phone): what closes it, after a pick
    var close: (() -> Void)?

    var body: some View {
        if close != nil {
            VStack(spacing: 0) {
                DrawerHeader(title: tr("Sloppy Balloon")) { actions }
                list.scrollContentBackground(.hidden).listStyle(.plain).environment(\.defaultMinListRowHeight, 40)
            }
        } else {
            // the system's sidebar: on the iPad and the Mac it floats on glass
            list
                .listStyle(.sidebar)
                .navigationTitle(tr("Sloppy Balloon"))
                .toolbar {
                    ToolbarItem(placement: .barLeading) { mentionsButton }
                    ToolbarItem(placement: .primaryAction) { mainMenu }
                }
        }
    }

    @ViewBuilder
    private var actions: some View {
        mentionsButton
        mainMenu
    }

    private var mentionsButton: some View {
        Button { model.mentionsWanted = true } label: {
            Image(systemName: model.mentionsUnseen > 0 ? "bell.badge" : "bell")
        }
        .accessibilityLabel(tr("Mentions"))
    }

    private var mainMenu: some View {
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
        .plainMenu()
    }

    private var selection: Binding<UInt64?> {
        @Bindable var pane = pane
        return close == nil ? $pane.selected : .constant(nil)
    }

    @ViewBuilder
    private var netSections: some View {
            ForEach(sortedNets) { net in
                // a section per group (Matrix: spaces, rooms, conversations); the network's
                // heading over the first
                ForEach(Array(groups(of: net).enumerated()), id: \.element.0) { i, group in
                    Section {
                        ForEach(group.1) { buf in
                            row(buf)
                                .contextMenu {
                                    if buf.info.kind != .server {
                                        Button(closeWords(buf), systemImage: "xmark", role: .destructive) { model.close(buf.id) }
                                    }
                                }
                                .swipeActions {
                                    if buf.info.kind != .server {
                                        Button(closeWords(buf), systemImage: "xmark", role: .destructive) { model.close(buf.id) }
                                    }
                                }
                        }
                    } header: {
                        if i == 0 {
                            HStack {
                                NetHeader(net: net)
                                Spacer()
                                Menu { netMenu(net.configId, net.id) } label: { Image(systemName: "ellipsis.circle") }
                            .plainMenu()
                                    .accessibilityLabel(trf("{name}: more", ["name": net.info.name]))
                            }
                            .contextMenu { netMenu(net.configId, net.id) }
                        } else {
                            Text(groupName(group.0)).font(.footnote).padding(.leading, 12)
                        }
                    }
                }
            }
    }

    @ViewBuilder
    private var lonelySections: some View {
            // accounts without networks (not logged in yet, or refused): to change or remove them
            ForEach(lonelyAccounts, id: \.id) { a in
                Section {
                    if let st = model.accountState[a.id], !st.text.isEmpty {
                        Text(st.text).font(.callout).foregroundStyle(st.error ? .red : .secondary)
                    }
                } header: {
                    HStack {
                        Text(a.name)
                        Spacer()
                        Menu { netMenu(a.id, nil) } label: { Image(systemName: "ellipsis.circle") }
                            .plainMenu()
                            .accessibilityLabel(trf("{name}: more", ["name": a.name]))
                    }
                    .contextMenu { netMenu(a.id, nil) }
                }
            }
    }

    private var list: some View {
        List(selection: selection) {
            netSections
            lonelySections
        }
        .sheet(isPresented: Binding(get: { model.mentionsWanted }, set: { model.mentionsWanted = $0 })) { MentionsView().sheetSize() }
        .sheet(item: Binding(get: { listingChannels.map { Ident(id: "\($0)") } }, set: { listingChannels = $0.flatMap { UInt64($0.id) } })) { n in
            ChannelList(network: UInt64(n.id) ?? 0)
        }
        .sheet(item: Binding(get: { ignoring.map { Ident(id: "\($0)") } }, set: { ignoring = $0.flatMap { UInt64($0.id) } })) { n in
            NavigationStack {
                IgnoredList(network: UInt64(n.id) ?? 0)
                    .toolbar { ToolbarItem(placement: .cancellationAction) { Button(tr("Done")) { ignoring = nil } } }
            }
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

    private var lonelyAccounts: [(id: String, name: String)] {
        let used = Set(model.nets.values.map(\.configId))
        return model.configs.compactMap { c in
            guard let id = c["id"] as? String, !used.contains(id) else { return nil }
            let name = c["name"] as? String ?? ""
            return (id, name.isEmpty ? (c["url"] as? String ?? c["host"] as? String ?? id) : name)
        }
    }

    /// A buffer in the list; in a panel, a tap opens it and closes the panel.
    @ViewBuilder
    private func row(_ buf: Buf) -> some View {
        if let close {
            Button {
                pane.selected = buf.id
                close()
            } label: {
                BufferRow(buf: buf, server: buf.info.kind == .server).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .listRowSeparator(.hidden)
            .listRowBackground(
                RoundedRectangle(cornerRadius: 12)
                    .fill(pane.selected == buf.id ? Color.accentColor.opacity(0.22) : .clear)
                    .padding(.horizontal, 8))
        } else {
            BufferRow(buf: buf, server: buf.info.kind == .server).tag(buf.id)
        }
    }

    /// A channel is left, a conversation or room closed.
    private func closeWords(_ buf: Buf) -> String {
        buf.info.kind == .channel ? tr("Leave") : tr("Close")
    }

    private var sortedNets: [Net] {
        model.nets.values.sorted { $0.info.id < $1.info.id }
    }

    /// The server window first, then as Linux: invitations, spaces, loose rooms, private
    /// conversations; channels before queries; by name.
    private func buffers(of net: Net) -> [Buf] {
        func group(_ b: Buf) -> (Int, String) {
            switch b.info.group {
            case "", "invites": return (0, "")
            case "rooms": return (2, "")
            case "people": return (3, "")
            case let space: return (1, space.lowercased())
            }
        }
        return model.bufs.values.filter { $0.info.network == net.id }.sorted { a, b in
            if (a.info.kind == .server) != (b.info.kind == .server) { return a.info.kind == .server }
            let (ga, gb) = (group(a), group(b))
            if ga != gb { return ga < gb }
            if (a.info.kind == .channel) != (b.info.kind == .channel) { return a.info.kind == .channel }
            return a.name.lowercased() < b.name.lowercased()
        }
    }

    /// The buffers in their groups, in order; the server window in the first.
    private func groups(of net: Net) -> [(String, [Buf])] {
        var out: [(String, [Buf])] = []
        for b in buffers(of: net) {
            let g = b.info.kind == .server ? "" : b.info.group
            if out.last?.0 == g { out[out.count - 1].1.append(b) } else { out.append((g, [b])) }
        }
        return out
    }

    private func groupName(_ g: String) -> String {
        switch g {
        case "invites": return tr("Invitations")
        case "rooms": return tr("Rooms")
        case "people": return tr("Conversations")
        default: return g
        }
    }

    @ViewBuilder
    private func netMenu(_ configId: String, _ network: UInt64?) -> some View {
        Button(tr("Edit Network…"), systemImage: "pencil") { editing = configId }
        if model.matrix(configId) != nil {
            Button(tr("Find a Room…"), systemImage: "magnifyingglass") { findingRooms = configId }
        }
        if model.matrix(configId) != nil {
            Button(tr("Sign In Again"), systemImage: "person.badge.key") { model.signInAgain(configId) }
        }
        if let network, model.canListChannels(network) {
            Button(tr("Channels…"), systemImage: "list.bullet") { listingChannels = network }
        }
        if let network {
            Button(tr("Ignored People…"), systemImage: "speaker.slash") { ignoring = network }
        }
        Button(tr("Remove Network…"), systemImage: "trash", role: .destructive) { removing = configId }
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
