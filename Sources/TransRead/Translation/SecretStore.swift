import Foundation

// MARK: - API Key 本地文件存储（权限 0600）
// 显式偏离规范六.3（Keychain）：App 为 ad-hoc 签名，每次重新构建签名都变化，
// 钥匙串 ACL 随之失效，导致每次启动都弹出「输入本机密码」授权框。
// 改用用户目录下 0600 权限文件（仅本用户可读写），零弹窗。

enum SecretStore {
    /// Key 文件路径：~/Library/Application Support/TransRead/glm-api-key
    static var keyFileURL: URL {
        AppPaths.appSupport.appendingPathComponent("glm-api-key")
    }

    static func set(_ value: String) {
        let url = keyFileURL
        guard !value.isEmpty else {
            try? FileManager.default.removeItem(at: url)
            return
        }
        do {
            try FileManager.default.createDirectory(
                at: AppPaths.appSupport, withIntermediateDirectories: true
            )
            try value.write(to: url, atomically: true, encoding: .utf8)
            // 收紧权限：仅当前用户可读写（rwx------ → 对文件即 rw-------）
            try FileManager.default.setAttributes(
                [.posixPermissions: 0o600], ofItemAtPath: url.path
            )
        } catch {
            assertionFailure("写入 Key 文件失败: \(error.localizedDescription)")
        }
    }

    static func get() -> String? {
        let content = try? String(contentsOf: keyFileURL, encoding: .utf8)
        let trimmed = content?.trimmingCharacters(in: .whitespacesAndNewlines)
        return (trimmed?.isEmpty == false) ? trimmed : nil
    }

    static func delete() {
        try? FileManager.default.removeItem(at: keyFileURL)
    }
}
