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
    }
}

struct ContentView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.horizontalSizeClass) private var width
    /// on a phone: the channels in their panel over the conversation
    @State private var showingList = true

    @ViewBuilder
    private var detail: some View {
        if let b = model.selected, model.bufs[b] != nil {
            ChatView(buffer: b).id(b)
        } else {
            ContentUnavailableView {
                Label(tr("Sloppy Balloon"), systemImage: "bubble.left.and.bubble.right")
            } description: {
                Text(model.configs.isEmpty ? tr("Add a network to start chatting.") : tr("Pick a channel."))
            } actions: {
                if model.configs.isEmpty {
                    Button(tr("Add Network…")) { addingNetwork = true }.buttonStyle(.borderedProminent)
                }
            }
        }
    }
    @State private var addingNetwork = false
    @State private var enteringKey: String?
    @State private var key = ""

    var body: some View {
        @Bindable var model = model
        Group {
            if width == .compact {
                // a phone: the conversation fills the screen, the channels slide in over it
                NavigationStack {
                    detail
                        .toolbar {
                            ToolbarItem(placement: .topBarLeading) {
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
                    BufferList(addingNetwork: $addingNetwork, showingSettings: $model.showingSettings) {
                        withAnimation(.snappy) { showingList = false }
                    }
                }
            } else {
                NavigationSplitView {
                    BufferList(addingNetwork: $addingNetwork, showingSettings: $model.showingSettings)
                } detail: {
                    detail
                }
            }
        }
        .preferredColorScheme(model.string("color_scheme") == "dark" ? .dark : model.string("color_scheme") == "light" ? .light : nil)
        .sheet(isPresented: $addingNetwork) { NetworkForm(configId: nil) }
        .sheet(isPresented: $model.showingSettings) { SettingsView() }
        .sheet(item: $model.verification) { v in VerificationView(verification: v) }
        .sheet(item: Binding(get: { model.whois.map(WhoisItem.init) }, set: { model.whois = $0?.info })) { w in
            WhoisView(info: w.info)
        }
        .sheet(item: Binding(get: { model.showingBans.map { Ident(id: "\($0)") } }, set: { model.showingBans = $0.flatMap { UInt64($0.id) } })) { b in
            BansView(buffer: UInt64(b.id) ?? 0)
        }
        .alert(
            tr("Recovery key"), isPresented: Binding(get: { model.recoveryKey != nil }, set: { if !$0 { model.recoveryKey = nil } })
        ) {
            Button(tr("Copy")) { UIPasteboard.general.string = model.recoveryKey }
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
            TextField(tr("Recovery key"), text: $key).textInputAutocapitalization(.never).autocorrectionDisabled()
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
            if model.configs.isEmpty { addingNetwork = true }
        }
    }
}

/// Logging in to Matrix in the browser: the core's little server on 127.0.0.1 gets the answer
/// while the app is in front, then the account says Session and the browser goes away.
struct BrowserLogin: UIViewControllerRepresentable {
    let url: URL?
    let done: () -> Void

    func makeUIViewController(context: Context) -> UIViewController { UIViewController() }

    func updateUIViewController(_ vc: UIViewController, context: Context) {
        let c = context.coordinator
        if let url, c.shown != url {
            c.shown = url
            c.session?.cancel()
            let s = ASWebAuthenticationSession(url: url, callbackURLScheme: "sloppyballoon") { _, _ in
                DispatchQueue.main.async { done() }
            }
            s.presentationContextProvider = c
            s.prefersEphemeralWebBrowserSession = false
            c.anchor = vc.view.window
            c.session = s
            s.start()
        } else if url == nil, c.shown != nil {
            c.shown = nil
            c.session?.cancel()
            c.session = nil
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    final class Coordinator: NSObject, ASWebAuthenticationPresentationContextProviding {
        var shown: URL?
        var session: ASWebAuthenticationSession?
        weak var anchor: UIWindow?

        func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
            anchor ?? ASPresentationAnchor()
        }
    }
}

struct WhoisItem: Identifiable {
    let info: WhoisInfo
    var id: String { info.nick }
}
