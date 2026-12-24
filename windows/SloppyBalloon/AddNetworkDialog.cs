using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using SloppyBalloon.Model;

namespace SloppyBalloon;

/// <summary>A network to add: IRC directly, or an account on The Lounge.</summary>
internal sealed class AddNetworkDialog : ContentDialog
{
    private readonly RadioButtons kind = new() { MaxColumns = 3 };
    private readonly StackPanel irc = new() { Spacing = 12 };
    private readonly StackPanel lounge = new() { Spacing = 12 };
    private readonly StackPanel matrix = new() { Spacing = 12 };
    private readonly TextBox name, host, port, nick, channels, url, user, homeserver, mxUser;
    private readonly CheckBox tls;
    private readonly PasswordBox password, mxPassword;

    public JsonObject? Result { get; private set; }

    public AddNetworkDialog(AppModel m)
    {
        Title = m.T("Add a Network");
        PrimaryButtonText = m.T("Add");
        CloseButtonText = m.T("Cancel");
        DefaultButton = ContentDialogButton.Primary;

        kind.Items.Add("IRC");
        kind.Items.Add("The Lounge");
        kind.Items.Add("Matrix");
        kind.SelectedIndex = 0;
        kind.SelectionChanged += (_, _) => Switch();

        name = Field(irc, m.T("Name"), "Libera.Chat");
        host = Field(irc, m.T("Server"), "irc.libera.chat");
        port = Field(irc, m.T("Port"), "6697");
        tls = new CheckBox { Content = m.T("Encrypted (TLS)"), IsChecked = true };
        tls.Click += (_, _) => port.Text = tls.IsChecked == true ? "6697" : "6667";
        irc.Children.Add(tls);
        nick = Field(irc, m.T("Nickname"), "");
        channels = Field(irc, m.T("Channels"), "#sloppyballoon");

        url = Field(lounge, m.T("Address"), "https://lounge.example.org");
        user = Field(lounge, m.T("User name"), "");
        password = new PasswordBox { Header = m.T("Password") };
        lounge.Children.Add(password);

        homeserver = Field(matrix, m.T("Server"), "matrix.org");
        mxUser = Field(matrix, m.T("User name"), "@you:matrix.org");
        mxPassword = new PasswordBox { Header = m.T("Password") };
        matrix.Children.Add(mxPassword);
        matrix.Children.Add(new TextBlock
        {
            Text = m.T("Leave the password empty to sign in in your browser, where the server asks for that."),
            TextWrapping = TextWrapping.Wrap, Opacity = 0.7,
        });

        port.Text = "6697";
        var all = new StackPanel { Spacing = 16, MinWidth = 380 };
        all.Children.Add(kind);
        all.Children.Add(irc);
        all.Children.Add(lounge);
        all.Children.Add(matrix);
        Content = new ScrollViewer { Content = all };
        Switch();

        PrimaryButtonClick += (_, e) =>
        {
            Result = kind.SelectedIndex switch { 1 => Lounge(), 2 => Matrix(), _ => Irc() };
            if (Result == null) e.Cancel = true;
        };
    }

    private static TextBox Field(Panel to, string header, string placeholder)
    {
        var t = new TextBox { Header = header, PlaceholderText = placeholder };
        to.Children.Add(t);
        return t;
    }

    private void Switch()
    {
        irc.Visibility = kind.SelectedIndex == 0 ? Visibility.Visible : Visibility.Collapsed;
        lounge.Visibility = kind.SelectedIndex == 1 ? Visibility.Visible : Visibility.Collapsed;
        matrix.Visibility = kind.SelectedIndex == 2 ? Visibility.Visible : Visibility.Collapsed;
    }

    private JsonObject? Irc()
    {
        if (string.IsNullOrWhiteSpace(host.Text) || string.IsNullOrWhiteSpace(nick.Text)) return null;
        var chans = new JsonArray();
        foreach (var c in channels.Text.Split(new[] { ' ', ',' }, StringSplitOptions.RemoveEmptyEntries))
            chans.Add(c);
        return new JsonObject
        {
            ["type"] = "irc",
            ["name"] = string.IsNullOrWhiteSpace(name.Text) ? host.Text.Trim() : name.Text.Trim(),
            ["host"] = host.Text.Trim(),
            ["port"] = int.TryParse(port.Text, out var p) ? p : (tls.IsChecked == true ? 6697 : 6667),
            ["tls"] = tls.IsChecked == true,
            ["nick"] = nick.Text.Trim(),
            ["autojoin"] = chans,
        };
    }

    private JsonObject? Matrix()
    {
        if (string.IsNullOrWhiteSpace(homeserver.Text)) return null;
        return new JsonObject
        {
            ["type"] = "matrix",
            ["name"] = homeserver.Text.Trim(),
            ["homeserver"] = homeserver.Text.Trim(),
            ["user"] = mxUser.Text.Trim(),
            ["password"] = mxPassword.Password,
        };
    }

    private JsonObject? Lounge()
    {
        if (string.IsNullOrWhiteSpace(url.Text) || string.IsNullOrWhiteSpace(user.Text)) return null;
        return new JsonObject
        {
            ["type"] = "lounge",
            ["name"] = user.Text.Trim(),
            ["url"] = url.Text.Trim(),
            ["user"] = user.Text.Trim(),
            ["password"] = password.Password,
        };
    }
}
