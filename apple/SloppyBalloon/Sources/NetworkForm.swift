// Adding or changing a network: The Lounge, Matrix or IRC, with the fields the Linux app has
// and the same names in the settings.
import BalloonCore
import SwiftUI

struct NetworkForm: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    /// nil: a new network
    let configId: String?

    enum Kind: String, CaseIterable {
        case lounge, matrix, irc
    }

    @State private var kind = Kind.lounge
    @State private var name = ""
    @State private var autoconnect = true
    // The Lounge
    @State private var url = ""
    @State private var luser = ""
    @State private var lpassword = ""
    @State private var lverify = true
    // Matrix
    @State private var homeserver = ""
    @State private var muser = ""
    @State private var mpassword = ""
    // IRC
    @State private var host = ""
    @State private var port = "6697"
    @State private var tls = true
    @State private var verify = true
    @State private var serverPassword = ""
    @State private var nick = ""
    @State private var altNick = ""
    @State private var username = ""
    @State private var realname = ""
    @State private var saslUser = ""
    @State private var saslPassword = ""
    @State private var autojoin = ""

    var body: some View {
        NavigationStack {
            Form {
                if configId == nil {
                    Section {
                        Picker(tr("Kind"), selection: $kind) {
                            Text("The Lounge").tag(Kind.lounge)
                            Text("Matrix").tag(Kind.matrix)
                            Text("IRC").tag(Kind.irc)
                        }
                        .pickerStyle(.segmented)
                    } footer: {
                        Text(explanation)
                    }
                }
                Section {
                    TextField(tr("Name"), text: $name, prompt: Text(defaultName))
                    Toggle(tr("Connect on start"), isOn: $autoconnect)
                }
                switch kind {
                case .lounge: loungeFields
                case .matrix: matrixFields
                case .irc: ircFields
                }
            }
            .navigationTitle(configId == nil ? tr("New Network") : tr("Edit Network"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(configId == nil ? tr("Add") : tr("Save")) {
                        save()
                        dismiss()
                    }
                    .disabled(!complete)
                }
            }
            .onAppear(perform: load)
        }
    }

    private var explanation: String {
        switch kind {
        case .lounge:
            return tr("Your The Lounge server stays connected to IRC while your phone sleeps; the app catches up when you open it.")
        case .matrix:
            return tr("Log in to your Matrix account: its rooms, private conversations and history, encrypted ones too. Leave the password empty to log in in your browser, when your server works that way. After the first login only a session is kept.")
        case .irc:
            return tr("A direct connection to an IRC server. On the iPhone it ends when the app goes to the background; use The Lounge to stay connected.")
        }
    }

    private var defaultName: String {
        switch kind {
        case .lounge: return "The Lounge"
        case .matrix: return "Matrix"
        case .irc: return host.isEmpty ? "IRC" : host
        }
    }

    private var complete: Bool {
        switch kind {
        case .lounge: return !trim(url).isEmpty && !trim(luser).isEmpty
        case .matrix: return !trim(homeserver).isEmpty
        case .irc: return !trim(host).isEmpty && !trim(nick).isEmpty
        }
    }

    @ViewBuilder private var loungeFields: some View {
        Section(tr("Server")) {
            TextField(tr("Address"), text: $url, prompt: Text("https://lounge.example.org"))
                .keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
            Toggle(tr("Check the certificate"), isOn: $lverify)
        }
        Section(tr("Login")) {
            TextField(tr("User name"), text: $luser).textInputAutocapitalization(.never).autocorrectionDisabled()
            SecureField(configId == nil ? tr("Password") : tr("New password (empty: keep)"), text: $lpassword)
        }
    }

    @ViewBuilder private var matrixFields: some View {
        Section(tr("Server")) {
            TextField(tr("Homeserver"), text: $homeserver, prompt: Text("matrix.org"))
                .keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
        }
        Section {
            TextField(tr("User name"), text: $muser, prompt: Text("@alice:matrix.org"))
                .textInputAutocapitalization(.never).autocorrectionDisabled()
            SecureField(tr("Password"), text: $mpassword)
        } header: {
            Text(tr("Login"))
        } footer: {
            Text(tr("No password: you log in in the browser."))
        }
    }

    @ViewBuilder private var ircFields: some View {
        Section(tr("Server")) {
            TextField(tr("Host"), text: $host, prompt: Text("irc.libera.chat"))
                .keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
            TextField(tr("Port"), text: $port).keyboardType(.numberPad)
            Toggle(tr("Encrypted (TLS)"), isOn: $tls)
                .onChange(of: tls) { _, on in
                    if on, port == "6667" { port = "6697" }
                    if !on, port == "6697" { port = "6667" }
                }
            if tls { Toggle(tr("Check the certificate"), isOn: $verify) }
            SecureField(tr("Server password"), text: $serverPassword)
        }
        Section(tr("You")) {
            TextField(tr("Nickname"), text: $nick).textInputAutocapitalization(.never).autocorrectionDisabled()
            TextField(tr("Alternative nickname"), text: $altNick).textInputAutocapitalization(.never).autocorrectionDisabled()
            TextField(tr("User name"), text: $username).textInputAutocapitalization(.never).autocorrectionDisabled()
            TextField(tr("Real name"), text: $realname)
        }
        Section(tr("SASL")) {
            TextField(tr("Account"), text: $saslUser).textInputAutocapitalization(.never).autocorrectionDisabled()
            SecureField(tr("Password"), text: $saslPassword)
        }
        Section {
            TextField(tr("Channels"), text: $autojoin, prompt: Text("#balloon #help"))
                .textInputAutocapitalization(.never).autocorrectionDisabled()
        } header: {
            Text(tr("Join on connect"))
        }
    }

    private func trim(_ s: String) -> String { s.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func load() {
        guard let id = configId, let c = model.config(id) else { return }
        let s = { (k: String) in c[k] as? String ?? "" }
        kind = Kind(rawValue: s("type")) ?? .irc
        name = s("name")
        autoconnect = c["autoconnect"] as? Bool ?? true
        url = s("url")
        luser = s("user")
        lverify = c["verify_tls"] as? Bool ?? true
        homeserver = s("homeserver")
        muser = s("user")
        host = s("host")
        port = (c["port"] as? NSNumber).map { "\($0.intValue)" } ?? (s("port").isEmpty ? "6697" : s("port"))
        tls = c["tls"] as? Bool ?? true
        verify = c["verify_tls"] as? Bool ?? true
        serverPassword = s("password")
        nick = s("nick")
        altNick = s("alt_nick")
        username = s("username")
        realname = s("realname")
        saslUser = s("sasl_user")
        saslPassword = s("sasl_password")
        autojoin = (c["autojoin"] as? [String] ?? []).joined(separator: " ")
    }

    private func save() {
        var c: [String: Any] = configId.flatMap { model.config($0) } ?? [:]
        c["name"] = trim(name).isEmpty ? defaultName : trim(name)
        c["autoconnect"] = autoconnect
        c["type"] = kind.rawValue
        switch kind {
        case .matrix:
            let (hs, mu) = (trim(homeserver), trim(muser))
            if hs != c["homeserver"] as? String || mu != c["user"] as? String {
                // another account: a fresh session and store
                c["session"] = ""
                if let id = configId { try? FileManager.default.removeItem(at: AppModel.matrixStore(id)) }
            }
            c["homeserver"] = hs
            c["user"] = mu
            if !mpassword.isEmpty {
                c["password"] = mpassword
                c["session"] = ""
            }
        case .lounge:
            c["url"] = trim(url)
            if trim(luser) != c["user"] as? String { c["token"] = "" }
            c["user"] = trim(luser)
            if !lpassword.isEmpty {
                c["password"] = lpassword
                c["token"] = ""
            }
            c["verify_tls"] = lverify
        case .irc:
            c["host"] = trim(host)
            c["port"] = Int(trim(port)) ?? (tls ? 6697 : 6667)
            c["tls"] = tls
            c["verify_tls"] = verify
            c["password"] = serverPassword
            c["nick"] = trim(nick).split(separator: " ").first.map(String.init) ?? ""
            c["alt_nick"] = trim(altNick)
            c["username"] = trim(username)
            c["realname"] = trim(realname)
            c["sasl_user"] = trim(saslUser)
            c["sasl_password"] = saslPassword
            // "#chan key #other": each channel with its key
            var aj: [String] = []
            for w in autojoin.split(whereSeparator: \.isWhitespace).map(String.init) {
                if let f = w.first, "#&+!".contains(f) {
                    aj.append(w)
                } else if !aj.isEmpty {
                    aj[aj.count - 1] += " \(w)"
                }
            }
            c["autojoin"] = aj
        }
        if let id = configId {
            model.changeNetwork(id, c)
        } else {
            model.addNetwork(c)
        }
    }
}
