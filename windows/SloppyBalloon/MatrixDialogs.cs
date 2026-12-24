using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using SloppyBalloon.Model;
using uniffi.balloon_core;
using Style = Microsoft.UI.Xaml.Style;

namespace SloppyBalloon;

/// <summary>Matrix's keys: the recovery key (entered, or shown once it is made), and verifying
/// this device with another one by comparing emoji.</summary>
internal static class MatrixDialogs
{
    public static async Task EnterKey(AppModel m, string id, XamlRoot root)
    {
        var key = new TextBox { PlaceholderText = "EsT… …", Width = 400, FontFamily = new Microsoft.UI.Xaml.Media.FontFamily("Consolas") };
        var box = new StackPanel { Spacing = 12 };
        box.Children.Add(new TextBlock
        {
            Text = m.T("The recovery key you saved when you set up recovery, or the passphrase."),
            TextWrapping = TextWrapping.Wrap,
        });
        box.Children.Add(key);
        var d = new ContentDialog
        {
            XamlRoot = root, Title = m.T("Recovery Key"), Content = box,
            PrimaryButtonText = m.T("Unlock"), CloseButtonText = m.T("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        if (await d.ShowAsync() == ContentDialogResult.Primary && key.Text.Trim().Length > 0)
            m.Matrix(id)?.Recover(key.Text.Trim());
    }

    public static async Task ShowKey(AppModel m, string key, XamlRoot root)
    {
        var box = new StackPanel { Spacing = 12 };
        box.Children.Add(new TextBlock
        {
            Text = m.T("Keep this recovery key somewhere safe, such as a password manager. With it you can read your encrypted messages on a new device."),
            TextWrapping = TextWrapping.Wrap,
        });
        box.Children.Add(new TextBox
        {
            Text = key, IsReadOnly = true, TextWrapping = TextWrapping.Wrap,
            FontFamily = new Microsoft.UI.Xaml.Media.FontFamily("Consolas"),
        });
        var d = new ContentDialog
        {
            XamlRoot = root, Title = m.T("Your Recovery Key"), Content = box,
            PrimaryButtonText = m.T("Copy"), CloseButtonText = m.T("Done"),
        };
        if (await d.ShowAsync() == ContentDialogResult.Primary)
        {
            var p = new Windows.ApplicationModel.DataTransfer.DataPackage();
            p.SetText(key);
            Windows.ApplicationModel.DataTransfer.Clipboard.SetContent(p);
        }
    }
}

/// <summary>A verification going on: its dialog follows the core's states until it is done.</summary>
internal sealed class VerifyDialog : ContentDialog
{
    private readonly AppModel model;
    private readonly StackPanel box = new() { Spacing = 16, MinWidth = 360 };
    public string Flow { get; private set; } = "";
    public string ConfigId { get; private set; } = "";
    private string state = "";

    public VerifyDialog(AppModel m)
    {
        model = m;
        Title = m.T("Verify");
        Content = box;
        CloseButtonText = m.T("Cancel");
        CloseButtonClick += (_, _) =>
        {
            if (state is not ("done" or "cancelled")) model.Matrix(ConfigId)?.VerifyCancel(Flow);
        };
    }

    public void Update(string configId, MatrixEvent.Verification v)
    {
        ConfigId = configId;
        Flow = v.Flow;
        state = v.State;
        var a = model.Matrix(configId);
        box.Children.Clear();
        PrimaryButtonText = SecondaryButtonText = "";
        TextBlock Text(string t, double size = 14) => new()
        {
            Text = t, TextWrapping = TextWrapping.Wrap, FontSize = size, HorizontalAlignment = HorizontalAlignment.Center,
            TextAlignment = TextAlignment.Center,
        };
        switch (v.State)
        {
            case "requested":
                box.Children.Add(Text(model.T("{device} wants to verify this device.").Replace("{device}", v.Device)));
                var accept = new Button { Content = model.T("Accept"), Style = (Style)Application.Current.Resources["AccentButtonStyle"], HorizontalAlignment = HorizontalAlignment.Center };
                accept.Click += (_, _) => a?.VerifyAccept(v.Flow);
                box.Children.Add(accept);
                break;
            case "emojis":
                box.Children.Add(Text(model.T("Do these emoji appear on the other device, in the same order?")));
                box.Children.Add(Text(string.Join("  ", v.Emojis), 36));
                var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 12, HorizontalAlignment = HorizontalAlignment.Center };
                var differ = new Button { Content = model.T("They Differ") };
                differ.Click += (_, _) => a?.VerifyMismatch(v.Flow);
                var match = new Button { Content = model.T("They Match"), Style = (Style)Application.Current.Resources["AccentButtonStyle"] };
                match.Click += (_, _) => a?.VerifyConfirm(v.Flow);
                row.Children.Add(differ);
                row.Children.Add(match);
                box.Children.Add(row);
                break;
            case "done":
                box.Children.Add(Text("\u2714", 36));
                box.Children.Add(Text(model.T("This device is verified.")));
                CloseButtonText = model.T("Done");
                break;
            case "cancelled":
                box.Children.Add(Text(model.T("Verification stopped: {reason}").Replace("{reason}", v.Reason)));
                CloseButtonText = model.T("Done");
                break;
            default:
                box.Children.Add(new ProgressRing { IsActive = true });
                box.Children.Add(Text(model.T("Waiting for the other device…")));
                break;
        }
    }
}
