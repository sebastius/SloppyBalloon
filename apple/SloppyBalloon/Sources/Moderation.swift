// What the user can do about someone: ignore them, report a message, and see whom they
// ignore. The same on every protocol, as far as the protocol has it.
import BalloonCore
import SwiftUI

/// A line to report, as a sheet's item.
struct Reported: Identifiable {
    let line: Line
    var id: UInt64 { line.id }
}

/// Ignore (or stop) and Report…, in a message's menu.
struct ModerationButtons: View {
    @Environment(AppModel.self) private var model
    let buffer: UInt64
    let line: Line
    @Binding var reporting: Line?

    var body: some View {
        let on = model.isIgnored(buffer, line.nick)
        Button(
            on ? trf("Stop Ignoring {nick}", ["nick": line.nick]) : trf("Ignore {nick}", ["nick": line.nick]),
            systemImage: on ? "speaker.wave.2" : "speaker.slash"
        ) {
            model.ignore(buffer, line.nick, !on)
        }
        Button(tr("Report…"), systemImage: "exclamationmark.bubble", role: .destructive) { reporting = line }
    }
}

struct ReportSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let buffer: UInt64
    let line: Line
    @State private var reason = ""
    @State private var alsoIgnore = true

    var body: some View {
        NavigationStack {
            Form {
                Section(tr("Message")) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(line.nick).font(.headline)
                        Text(strip(text: line.text)).lineLimit(6)
                    }
                }
                if model.canReport(buffer) {
                    Section {
                        TextField(tr("Why (optional)"), text: $reason, axis: .vertical).lineLimit(2...5)
                    } footer: {
                        Text(tr("The message goes to the administrators of your Matrix server. They can act on it."))
                    }
                } else {
                    Section {
                        Text(tr("IRC has no way to report a message. Ask the network's operators or the channel's operators for help; most networks have a help channel, such as #help."))
                    }
                }
                Section {
                    Toggle(trf("Ignore {nick} too", ["nick": line.nick]), isOn: $alsoIgnore)
                } footer: {
                    Text(tr("You no longer see what they say, here or in the comic."))
                }
            }
            .navigationTitle(tr("Report"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(model.canReport(buffer) ? tr("Report") : tr("Done")) {
                        if model.canReport(buffer) { model.report(buffer, line, reason) }
                        if alsoIgnore, !model.isIgnored(buffer, line.nick) { model.ignore(buffer, line.nick, true) }
                        dismiss()
                    }
                }
            }
        }
    }
}

/// The people a network ignores, to stop ignoring them or to add someone.
struct IgnoredList: View {
    @Environment(AppModel.self) private var model
    let network: UInt64
    @Environment(\.dismiss) private var dismiss
    @State private var adding = false
    @State private var freeing = false
    @State private var who = ""

    var body: some View {
        let list = model.ignoredList(network)
        let server = model.nets[network]?.info.server ?? 0
        List {
            if isLounge {
                // The Lounge keeps the list itself: it shows it in the network's window
                Section {
                    Button(tr("Show the List"), systemImage: "list.bullet") {
                        model.input(server, "/ignorelist")
                        model.selected = server
                        model.showingSettings = false
                        dismiss()
                    }
                    Button(tr("Stop Ignoring Someone…"), systemImage: "speaker.wave.2") { freeing = true }
                } footer: {
                    Text(tr("The Lounge keeps this list on its server, for all your devices. It shows the list in the network's window."))
                }
            } else if list.isEmpty {
                Text(tr("Nobody is ignored")).foregroundStyle(.secondary)
            }
            ForEach(list, id: \.self) { w in
                Text(w)
                    .swipeActions {
                        Button(tr("Stop ignoring")) { model.ignore(server, w, false) }.tint(.blue)
                    }
            }
        }
        .navigationTitle(trf("Ignored on {name}", ["name": model.nets[network]?.info.name ?? ""]))
        .toolbar {
            Button { adding = true } label: { Image(systemName: "plus") }
                .accessibilityLabel(tr("Ignore someone"))
        }
        .alert(tr("Ignore someone"), isPresented: $adding) {
            TextField(isMatrix ? "@name:server" : tr("nick or mask"), text: $who)
                .textInputAutocapitalization(.never).autocorrectionDisabled()
            Button(tr("Ignore")) {
                let w = who.trimmingCharacters(in: .whitespaces)
                if !w.isEmpty { model.ignore(server, w, true) }
                who = ""
            }
            Button(tr("Cancel"), role: .cancel) { who = "" }
        }
        .alert(tr("Stop Ignoring Someone…"), isPresented: $freeing) {
            TextField(tr("nick or mask"), text: $who)
                .textInputAutocapitalization(.never).autocorrectionDisabled()
            Button(tr("Stop ignoring")) {
                let w = who.trimmingCharacters(in: .whitespaces)
                if !w.isEmpty { model.ignore(server, w, false) }
                who = ""
            }
            Button(tr("Cancel"), role: .cancel) { who = "" }
        }
    }

    private var isLounge: Bool {
        if case .lounge = model.backend(ofNetwork: network)?.1 { return true }
        return false
    }

    private var isMatrix: Bool {
        if case .matrix = model.backend(ofNetwork: network)?.1 { return true }
        return false
    }
}
