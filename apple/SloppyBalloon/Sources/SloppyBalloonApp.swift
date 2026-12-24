import AuthenticationServices
import BalloonCore
import SwiftUI

@main
struct SloppyBalloonApp: App {
    @State private var model = AppModel()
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
    @State private var addingNetwork = false
    @State private var showingSettings = false

    var body: some View {
        @Bindable var model = model
        NavigationSplitView {
            BufferList(addingNetwork: $addingNetwork, showingSettings: $showingSettings)
        } detail: {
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
        .sheet(isPresented: $addingNetwork) { NetworkForm(configId: nil) }
        .sheet(isPresented: $showingSettings) { SettingsView() }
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
        .onAppear {
            #if DEBUG
                // for screenshots in the simulator: -show settings | characters | none
                switch UserDefaults.standard.string(forKey: "show") {
                case "settings":
                    showingSettings = true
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
