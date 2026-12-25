import AuthenticationServices
import BalloonCore
import SwiftUI

@main
struct SloppyBalloonApp: App {
    @State private var model = AppModel()

    init() { TextFont.register() }
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environment(model)
                .onAppear { model.start() }
                .onChange(of: phase) { _, now in
                    if now == .active { model.resumed() }
                }
        }
        #if os(macOS)
            .defaultSize(width: 1100, height: 720)
        #endif
        // the menu bar of the Mac and of the iPad (and its shortcuts with a keyboard)
        .commands { MacCommands(model: model) }
        #if os(macOS)
            // the Mac's own settings window (⌘,)
            Settings {
                SettingsView()
                    .environment(model)
            }
            .windowResizability(.contentMinSize)
        #endif
    }
}

/// The menu bar of the Mac and the iPad: a network, the channels, the view.
    struct MacCommands: Commands {
        let model: AppModel

        var body: some Commands {
            CommandGroup(after: .newItem) {
                Button(tr("Add Network…")) { model.addingNetwork = true }
                    .keyboardShortcut("n", modifiers: [.command, .shift])
            }
            CommandMenu(tr("Channels")) {
                Button(tr("Previous Channel")) { model.step(-1) }
                    .keyboardShortcut(.upArrow, modifiers: [.command, .option])
                Button(tr("Next Channel")) { model.step(1) }
                    .keyboardShortcut(.downArrow, modifiers: [.command, .option])
                Divider()
                ForEach(1..<10) { n in
                    Button(trf("Channel {n}", ["n": "\(n)"])) { model.pick(n) }
                        .keyboardShortcut(KeyEquivalent(Character("\(n)")), modifiers: .command)
                }
                Divider()
                Button(tr("Show as Comic or Text")) {
                    if let b = model.selected { model.setShowsComic(b, !model.showsComic(b)) }
                }
                .keyboardShortcut("t", modifiers: [.command, .shift])
                Button(tr("Mentions")) { model.mentionsWanted = true }
                    .keyboardShortcut("m", modifiers: [.command, .shift])
            }
            #if os(iOS)
                // the Mac has its settings window for this
                CommandGroup(replacing: .appSettings) {
                    Button(tr("Settings…")) { model.showingSettings = true }
                        .keyboardShortcut(",", modifiers: .command)
                }
            #endif
        }
    }

struct ContentView: View {
    @Environment(AppModel.self) private var model
    /// this window, and the buffer it shows
    @State private var pane = Pane(model: nil)
    #if os(iOS)
        @Environment(\.horizontalSizeClass) private var width
    #endif
    #if os(macOS)
        @Environment(\.openSettings) private var openSettings
    #endif

    /// A phone (or a narrow iPad window): the channels in a panel over the conversation.
    private var compact: Bool {
        #if os(iOS)
            width == .compact
        #else
            false
        #endif
    }
    /// on a phone: the channels in their panel over the conversation
    @State private var showingList = true

    @ViewBuilder
    private var detail: some View {
        if let b = pane.selected, model.bufs[b] != nil {
            ChatView(buffer: b).id(b)
        } else {
            ContentUnavailableView {
                Label(tr("Sloppy Balloon"), systemImage: "bubble.left.and.bubble.right")
            } description: {
                Text(model.configs.isEmpty ? tr("Add a network to start chatting.") : tr("Pick a channel."))
            } actions: {
                if model.configs.isEmpty {
                    Button(tr("Add Network…")) { model.addingNetwork = true }.buttonStyle(.borderedProminent)
                }
            }
        }
    }
    @State private var enteringKey: String?
    @State private var key = ""

    var body: some View {
        dialogs(sheets(layout))
            .environment(pane)
            .onAppear(perform: join)
            .onDisappear {
                model.panes.removeAll { $0 === pane }
                if model.pane === pane { model.pane = model.panes.last }
            }
    }

    /// The window comes: it takes what was opened before there was one, and is used last now.
    private func join() {
        pane.model = model
        if let first = model.pane, !model.panes.contains(where: { $0 === first }), first !== pane {
            pane.selected = first.selected
        }
        model.panes.append(pane)
        model.pane = pane
    }

    /// The channels and the conversation, as the screen has room for.
    private var layout: some View {
        @Bindable var model = model
        return Group {
            if compact {
                // a phone: the conversation fills the screen, the channels slide in over it
                NavigationStack {
                    detail
                        .toolbar {
                            ToolbarItem(placement: .barLeading) {
                                Button { withAnimation(.snappy) { showingList = true } } label: {
                                    Image(systemName: "sidebar.leading")
                                }
                                .accessibilityLabel(tr("Channels"))
                            }
                        }
                }
                .overlay(alignment: .leading) {
                    // a swipe from the left edge brings the channels
                    Color.clear.frame(width: 18).contentShape(Rectangle())
                        .gesture(DragGesture(minimumDistance: 15).onEnded { g in
                            if g.translation.width > 50 { withAnimation(.snappy) { showingList = true } }
                        })
                }
                .drawer($showingList, edge: .leading, width: 310) {
                    BufferList(addingNetwork: $model.addingNetwork, showingSettings: $model.showingSettings) {
                        withAnimation(.snappy) { showingList = false }
                    }
                }
            } else {
                NavigationSplitView {
                    BufferList(addingNetwork: $model.addingNetwork, showingSettings: $model.showingSettings)
                } detail: {
                    detail
                }
            }
        }
        // to another screen (the iPhone Duo's other one, an iPad window made narrow): on a narrow
        // one the conversation that was open stays in sight, the channels in their panel
        .onChange(of: compact) { _, now in
            if now { showingList = pane.selected == nil }
        }
        .preferredColorScheme(model.string("color_scheme") == "dark" ? .dark : model.string("color_scheme") == "light" ? .light : nil)
    }

    /// The windows over it.
    private func sheets(_ content: some View) -> some View {
        @Bindable var model = model
        return content
        .sheet(isPresented: $model.addingNetwork) { NetworkForm(configId: nil) }
        #if os(macOS)
            // the Mac has a settings window of its own
            .onChange(of: model.showingSettings) { _, on in
                if on {
                    openSettings()
                    model.showingSettings = false
                }
            }
            #if DEBUG
                // for screenshots: -settings general|text|comic|… opens that part
                .task { if UserDefaults.standard.string(forKey: "settings") != nil { model.showingSettings = true } }
            #endif
        #else
            .sheet(isPresented: $model.showingSettings) { SettingsView() }
        #endif
        .sheet(item: $model.verification) { v in VerificationView(verification: v) }
        .sheet(item: Binding(get: { model.whois.map(WhoisItem.init) }, set: { model.whois = $0?.info })) { w in
            WhoisView(info: w.info)
        }
        .sheet(item: Binding(get: { model.showingBans.map { Ident(id: "\($0)") } }, set: { model.showingBans = $0.flatMap { UInt64($0.id) } })) { b in
            BansView(buffer: UInt64(b.id) ?? 0)
        }
    }

    /// The questions and messages, and what the app does when it opens.
    private func dialogs(_ content: some View) -> some View {
        content
        .alert(
            tr("Recovery key"), isPresented: Binding(get: { model.recoveryKey != nil }, set: { if !$0 { model.recoveryKey = nil } })
        ) {
            Button(tr("Copy")) { Clipboard.copy(model.recoveryKey ?? "") }
            Button(tr("Done"), role: .cancel) {}
        } message: {
            Text(trf("Write this key down and keep it safe: it unlocks your messages on a new device.\n\n{key}", ["key": model.recoveryKey ?? ""]))
        }
        .alert(
            model.alert ?? "", isPresented: Binding(get: { model.alert != nil }, set: { if !$0 { model.alert = nil } })
        ) {
            Button(tr("OK"), role: .cancel) {}
        }
        .background(BrowserLogin(url: model.loginURL) { model.loginURL = nil })
        .alert(
            model.endedSession.flatMap { model.config($0.id)?["name"] as? String } ?? "",
            isPresented: Binding(get: { model.endedSession != nil }, set: { if !$0 { model.endedSession = nil } }),
            presenting: model.endedSession
        ) { ended in
            Button(tr("Sign In Again")) { model.signInAgain(ended.id) }
            Button(tr("Later"), role: .cancel) {}
        } message: { ended in
            Text(ended.text)
        }
        .alert(
            tr("Unlock your encrypted messages"),
            isPresented: Binding(get: { model.unlocking != nil }, set: { if !$0 { model.unlocking = nil } }),
            presenting: model.unlocking
        ) { id in
            Button(tr("Enter recovery key")) { enteringKey = id }
            Button(tr("Use another device")) { model.matrix(id)?.verifySelf() }
            Button(tr("Later"), role: .cancel) {}
        } message: { id in
            Text(trf(
                "To read encrypted messages on {name} here too, enter your recovery key or verify this device with one where you are logged in already.",
                ["name": model.config(id)?["name"] as? String ?? ""]))
        }
        .alert(tr("Recovery key"), isPresented: Binding(get: { enteringKey != nil }, set: { if !$0 { enteringKey = nil } })) {
            TextField(tr("Recovery key"), text: $key).plainTyping()
            Button(tr("Unlock")) {
                if let id = enteringKey { model.matrix(id)?.recover(key: key) }
                key = ""
            }
            Button(tr("Cancel"), role: .cancel) { key = "" }
        }
        .onAppear {
            #if DEBUG
                // -open a channel: the panel of channels closed
                if UserDefaults.standard.string(forKey: "open") != nil { showingList = false }
                // for screenshots in the simulator: -show settings | characters | none
                switch UserDefaults.standard.string(forKey: "show") {
                case "settings":
                    model.showingSettings = true
                    return
                case "none": return
                default: break
                }
            #endif
            if model.configs.isEmpty { model.addingNetwork = true }
        }
    }
}

/// Logging in to Matrix in the browser: the core's little server on 127.0.0.1 gets the answer
/// while the app is in front, then the account says Session and the browser goes away.
/// A Matrix login in the browser: the system's sheet for it, over the window.
struct BrowserLogin: View {
    let url: URL?
    let done: () -> Void
    @State private var login = Login()

    var body: some View {
        Color.clear
            .onAppear { login.update(url, done) }
            .onChange(of: url) { _, u in login.update(u, done) }
    }

    @MainActor final class Login: NSObject, ASWebAuthenticationPresentationContextProviding {
        var shown: URL?
        var session: ASWebAuthenticationSession?

        func update(_ url: URL?, _ done: @escaping () -> Void) {
            if let url, shown != url {
                shown = url
                session?.cancel()
                let s = ASWebAuthenticationSession(url: url, callbackURLScheme: "sloppyballoon") { _, _ in
                    DispatchQueue.main.async { done() }
                }
                s.presentationContextProvider = self
                s.prefersEphemeralWebBrowserSession = false
                session = s
                s.start()
            } else if url == nil, shown != nil {
                shown = nil
                session?.cancel()
                session = nil
            }
        }

        nonisolated func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
            MainActor.assumeIsolated {
                #if os(macOS)
                    NSApplication.shared.keyWindow ?? ASPresentationAnchor()
                #else
                    UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
                        ?? ASPresentationAnchor()
                #endif
            }
        }
    }
}

struct WhoisItem: Identifiable {
    let info: WhoisInfo
    var id: String { info.nick }
}
