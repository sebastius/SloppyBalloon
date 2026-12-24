// Mentions and notifications: someone said your nick (or a highlight word), or wrote to you
// in private. As the Linux app: a list of mentions, and a notification when you do not look.
import BalloonCore
import SwiftUI
import UserNotifications

/// Someone mentioned you.
struct Mention: Identifiable {
    let buffer: UInt64
    let line: Line
    var id: UInt64 { line.id }
}

/// Shows notifications while the app is in front too, and opens a conversation on a tap.
final class Notifier: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    weak var model: AppModel?

    func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .sound, .list]
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        // names, not ids: a tap must still work after a restart
        guard let net = info["network"] as? String, let name = info["buffer"] as? String else { return }
        await MainActor.run { model?.show(network: net, buffer: name) }
    }
}

extension AppModel {
    /// Ask once whether the app may notify (when there is something to notify about).
    func askToNotify() {
        guard bool("notifications") || bool("notify_queries") else { return }
        #if DEBUG
            // not over the screenshots made with launch options
            if UserDefaults.standard.string(forKey: "show") != nil { return }
        #endif
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in }
    }

    /// A line came in: a mention to keep, and maybe a notification.
    func heard(_ buffer: UInt64, _ line: Line) {
        guard !line.own, !line.history, isTalk(line), !hides(line, buffer) else { return }
        let query = bufs[buffer]?.info.kind == .query
        if line.highlight {
            mentions.append(Mention(buffer: buffer, line: line))
            if mentions.count > 200 { mentions.removeFirst(mentions.count - 200) }
            if !showingMentions { mentionsUnseen += 1 }
        }
        let looking = selected == buffer && UIApplication.shared.applicationState == .active
        if !looking, bufs[buffer]?.info.muted != true,
            (line.highlight && bool("notifications")) || (query && bool("notify_queries"))
        {
            notify(buffer, line, query)
        }
    }

    private func notify(_ buffer: UInt64, _ line: Line, _ query: Bool) {
        guard let b = bufs[buffer], let net = nets[b.info.network] else { return }
        let c = UNMutableNotificationContent()
        c.title = query ? line.nick : "\(line.nick) — \(b.name)"
        c.body = String(strip(text: line.text).prefix(300))
        c.sound = .default
        c.threadIdentifier = "\(net.info.name)/\(b.info.name)"
        c.userInfo = ["network": net.info.name, "buffer": b.info.name]
        let r = UNNotificationRequest(identifier: "\(buffer)-\(line.id)", content: c, trigger: nil)
        UNUserNotificationCenter.current().add(r)
    }

    func inviteNotification(_ buffer: UInt64, _ room: String, _ inviter: String) {
        guard let b = bufs[buffer], let net = nets[b.info.network] else { return }
        let c = UNMutableNotificationContent()
        c.title = trf("{nick} invites you to {room}", ["nick": inviter, "room": room])
        c.sound = .default
        c.userInfo = ["network": net.info.name, "buffer": b.info.name]
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "invite-\(buffer)", content: c, trigger: nil))
    }

    /// The user looks at buffer: its notifications can go.
    func clearNotifications(_ buffer: UInt64) {
        guard let b = bufs[buffer], let net = nets[b.info.network] else { return }
        let thread = "\(net.info.name)/\(b.info.name)"
        let center = UNUserNotificationCenter.current()
        center.getDeliveredNotifications { list in
            let ids = list.filter { $0.request.content.threadIdentifier == thread }.map(\.request.identifier)
            center.removeDeliveredNotifications(withIdentifiers: ids)
        }
    }

    /// Open a buffer by its network's and its own name.
    func show(network: String, buffer: String) {
        if let b = bufs.values.first(where: { $0.info.name == buffer && nets[$0.info.network]?.info.name == network }) {
            selected = b.id
        }
    }

    /// The highlight words changed: the IRC networks hear of it (they mark the lines).
    func highlightWordsChanged() {
        restartIrcConfigs()
    }
}

struct MentionsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                if model.mentions.isEmpty {
                    Text(tr("Nobody mentioned you yet")).foregroundStyle(.secondary)
                }
                ForEach(model.mentions.reversed()) { m in
                    Button {
                        model.selected = m.buffer
                        dismiss()
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            HStack {
                                Text(m.line.nick).font(.headline)
                                Text(model.bufs[m.buffer]?.name ?? "").font(.subheadline).foregroundStyle(.secondary)
                                Spacer()
                                Text(Date(timeIntervalSince1970: m.line.time), format: .dateTime.hour().minute())
                                    .font(.caption).foregroundStyle(.tertiary)
                            }
                            Text(strip(text: m.line.text)).lineLimit(3)
                        }
                    }
                    .buttonStyle(.plain)
                }
            }
            .navigationTitle(tr("Mentions"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(tr("Clear")) { model.mentions = [] }.disabled(model.mentions.isEmpty)
                }
                ToolbarItem(placement: .confirmationAction) { Button(tr("Done")) { dismiss() } }
            }
        }
        .onAppear {
            model.showingMentions = true
            model.mentionsUnseen = 0
        }
        .onDisappear { model.showingMentions = false }
    }
}
