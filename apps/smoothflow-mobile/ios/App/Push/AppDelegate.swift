import UIKit
import UserNotifications

/// Notifications: shown while the app is open too, and a tap opens the session.
final class AppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    func application(_: UIApplication, didFinishLaunchingWithOptions _: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        return true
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
        guard let link, let url = URL(string: link), let id = FlowDeepLink.sessionId(from: url) else { return }
        Task { @MainActor in FlowEnvironment.current?.pendingSessionId = id }
    }
}
