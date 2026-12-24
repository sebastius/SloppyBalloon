// The password store of the core's settings: the Keychain, one item per network and field.
import BalloonCore
import Foundation
import Security

final class Keychain: SecretStore, @unchecked Sendable {
    private let service = "io.github.sebastius.SloppyBalloon"

    private func query(_ network: String, _ field: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: "\(network)/\(field)",
        ]
    }

    func store(network: String, field: String, value: String) -> Bool {
        let q = query(network, field)
        let data = Data(value.utf8)
        let found = SecItemUpdate(q as CFDictionary, [kSecValueData as String: data] as CFDictionary)
        if found == errSecSuccess { return true }
        var add = q
        add[kSecValueData as String] = data
        // readable after the first unlock, so the app can reconnect when it comes back
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(add as CFDictionary, nil) == errSecSuccess
    }

    func lookup(network: String, field: String) -> String? {
        var q = query(network, field)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess,
            let data = out as? Data
        else { return nil }
        return String(data: data, encoding: .utf8)
    }

    func clear(network: String, field: String) {
        SecItemDelete(query(network, field) as CFDictionary)
    }

    /// Every secret of a network (when it is removed).
    func clearAll(network: String) {
        for field in ["password", "sasl_password", "token", "session", "store_passphrase"] {
            clear(network: network, field: field)
        }
    }
}
