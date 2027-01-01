import UIKit
import UserNotifications

/// Notifications: shown while the app is open too, and a tap opens what they are about.
final class AppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    func application(_: UIApplication, didFinishLaunchingWithOptions _: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        return true
    }

    /// Where Apple reaches this phone. The Mac needs it, see `FlowClient.registerForPush`.
    func application(_: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
        FlowEnvironment.current?.pushToken = token.map { String(format: "%02x", $0) }.joined()
    }

    // UIApplicationDelegate makes this class @MainActor while the notification
    // protocol is nonisolated, so these hop and carry only Sendable values across.

    nonisolated func userNotificationCenter(
        _: UNUserNotificationCenter,
        willPresent _: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        completionHandler([.banner, .badge, .sound])
    }

    nonisolated func userNotificationCenter(
        _: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        let link = response.notification.request.content.userInfo["deepLink"] as? String
        completionHandler()
        guard let link, let url = URL(string: link) else { return }
        Task { @MainActor in FlowEnvironment.current?.open(notification: url) }
    }
}
