using Microsoft.Windows.AppNotifications;
using Microsoft.Windows.AppNotifications.Builder;

namespace SloppyBalloon.Model;

/// <summary>
/// Windows' notifications: a mention or a private message while the user looks elsewhere.
/// Clicking one shows its buffer.
/// </summary>
internal static class Notifier
{
    private static bool registered;

    /// <summary>A notification was clicked: the buffer it is about.</summary>
    public static event Action<ulong>? Opened;

    public static void Start()
    {
        try
        {
            AppNotificationManager.Default.NotificationInvoked += (_, e) =>
            {
                if (e.Arguments.TryGetValue("buffer", out var b) && ulong.TryParse(b, out var id)) Opened?.Invoke(id);
            };
            // the app's name and picture in the notification (an app without a package has none)
            var icon = Path.Combine(AppContext.BaseDirectory, "Assets", "SloppyBalloon.png");
            // (a registration of before, under another name, would stay otherwise)
            AppNotificationManager.Default.UnregisterAll();
            AppNotificationManager.Default.Register("Sloppy Balloon", new Uri(icon));
            registered = true;
        }
        catch (Exception e)
        {
            // no notifications (an old Windows, or turned off): the rest works on
            App.Log(e);
        }
    }

    public static void Stop()
    {
        if (!registered) return;
        try
        {
            AppNotificationManager.Default.Unregister();
        }
        catch (Exception)
        {
        }
    }

    public static void Show(ulong buffer, string title, string text)
    {
        if (!registered) return;
        try
        {
            var n = new AppNotificationBuilder()
                .AddArgument("buffer", buffer.ToString())
                .AddText(title)
                .AddText(text.Length > 300 ? text[..300] + "…" : text)
                .BuildNotification();
            n.Group = buffer.ToString();
            AppNotificationManager.Default.Show(n);
        }
        catch (Exception e)
        {
            App.Log(e);
        }
    }

    /// <summary>A buffer was opened: its notifications are read.</summary>
    public static async void Clear(ulong buffer)
    {
        if (!registered) return;
        try
        {
            await AppNotificationManager.Default.RemoveByGroupAsync(buffer.ToString());
        }
        catch (Exception)
        {
        }
    }
}
