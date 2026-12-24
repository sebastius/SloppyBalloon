using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using SloppyBalloon.Model;

namespace SloppyBalloon;

/// <summary>
/// A network to add or change: IRC directly, an account on The Lounge, or a Matrix account.
/// A password left empty when changing one keeps the one there is.
/// </summary>
internal sealed class NetworkDialog : ContentDialog
{
    private readonly RadioButtons kind = new() { MaxColumns = 3 };
    private readonly StackPanel irc = new() { Spacing = 12 };
    private readonly StackPanel lounge = new() { Spacing = 12 };
    private readonly StackPanel matrix = new() { Spacing = 12 };
    private readonly TextBox name, host, port, nick, altNick, username, realname, saslUser, channels;
    private readonly TextBox url, user, homeserver, mxUser;
    private readonly CheckBox tls, verifyTls, autoconnect, loungeVerify;
    private readonly PasswordBox serverPassword, saslPassword, password, mxPassword;
    private readonly bool editing;
    private readonly JsonObject? orig;

    public JsonObject? Result { get; private set; }

    private NetworkDialog(AppModel m, JsonObject? cfg)
    {
        editing = cfg != null;
        orig = cfg;
        Title = m.T(editing ? "Edit Network" : "Add a Network");
        PrimaryButtonText = m.T(editing ? "Save" : "Add");
        CloseButtonText = m.T("Cancel");
        DefaultButton = ContentDialogButton.Primary;

        kind.Items.Add("IRC");
        kind.Items.Add("The Lounge");
        kind.Items.Add("Matrix");
        kind.SelectionChanged += (_, _) => Switch();

        name = Field(irc, m.T("Name"), "Libera.Chat");
        host = Field(irc, m.T("Server"), "irc.libera.chat");
        port = Field(irc, m.T("Port"), "6697");
        tls = new CheckBox { Content = m.T("Encrypted (TLS)"), IsChecked = true };
        tls.Click += (_, _) => port.Text = tls.IsChecked == true ? "6697" : "6667";
        irc.Children.Add(tls);
        verifyTls = new CheckBox { Content = m.T("Check the certificate"), IsChecked = true };
        irc.Children.Add(verifyTls);
        nick = Field(irc, m.T("Nickname"), "");
        channels = Field(irc, m.T("Channels"), "#sloppyballoon");
        var more = new StackPanel { Spacing = 12 };
        altNick = Field(more, m.T("Second nickname"), "");
        username = Field(more, m.T("User name"), "");
        realname = Field(more, m.T("Real name"), "");
        serverPassword = new PasswordBox { Header = m.T("Server password") };
        more.Children.Add(serverPassword);
        saslUser = Field(more, m.T("Account (SASL)"), "");
        saslPassword = new PasswordBox { Header = m.T("Account password (SASL)") };
        more.Children.Add(saslPassword);
        irc.Children.Add(new Expander
        {
            Header = m.T("More"), Content = more, HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
        });

        url = Field(lounge, m.T("Address"), "https://lounge.example.org");
        user = Field(lounge, m.T("User name"), "");
        password = new PasswordBox { Header = m.T("Password") };
        lounge.Children.Add(password);
        loungeVerify = new CheckBox { Content = m.T("Check the certificate"), IsChecked = true };
        lounge.Children.Add(loungeVerify);

        homeserver = Field(matrix, m.T("Server"), "matrix.org");
        mxUser = Field(matrix, m.T("User name"), "@you:matrix.org");
        mxPassword = new PasswordBox { Header = m.T("Password") };
        matrix.Children.Add(mxPassword);
        matrix.Children.Add(new TextBlock
        {
            Text = m.T("Leave the password empty to sign in in your browser, where the server asks for that."),
            TextWrapping = TextWrapping.Wrap, Opacity = 0.7,
        });

        autoconnect = new CheckBox { Content = m.T("Connect when the app starts"), IsChecked = true };

        port.Text = "6697";
        var all = new StackPanel { Spacing = 16, MinWidth = 400 };
        all.Children.Add(kind);
        all.Children.Add(irc);
        all.Children.Add(lounge);
        all.Children.Add(matrix);
        all.Children.Add(autoconnect);
        Content = new ScrollViewer { Content = all, Padding = new Thickness(0, 0, 16, 0) };

        kind.SelectedIndex = 0;
        if (cfg != null) Fill(m, cfg);
        Switch();

        PrimaryButtonClick += (_, e) =>
        {
            Result = kind.SelectedIndex switch { 1 => Lounge(), 2 => Matrix(), _ => Irc() };
            if (Result == null) e.Cancel = true;
            else Result["autoconnect"] = autoconnect.IsChecked == true;
        };
    }

    /// <summary>Asks for a new network; null if the user cancelled.</summary>
    public static async Task<JsonObject?> Add(AppModel m, XamlRoot root)
    {
        var d = new NetworkDialog(m, null) { XamlRoot = root };
        return await d.ShowAsync() == ContentDialogResult.Primary ? d.Result : null;
    }

    /// <summary>A network changed by the user, and connected anew; false if they cancelled.</summary>
    public static async Task<bool> Edit(AppModel m, string id, XamlRoot root)
    {
        var cfg = m.Configs.FirstOrDefault(c => c["id"]?.GetValue<string>() == id);
        if (cfg == null) return false;
        var d = new NetworkDialog(m, cfg) { XamlRoot = root };
        if (await d.ShowAsync() != ContentDialogResult.Primary || d.Result is not { } r) return false;
        m.ChangeNetwork(id, r);
        return true;
    }

    public static async Task<bool> ConfirmRemove(AppModel m, string id, XamlRoot root)
    {
        var cfg = m.Configs.FirstOrDefault(c => c["id"]?.GetValue<string>() == id);
        var name = cfg?["name"]?.GetValue<string>() ?? id;
        var d = new ContentDialog
        {
            XamlRoot = root,
            Title = m.T("Remove {name}?").Replace("{name}", name),
            Content = m.T("Its settings and saved passwords go too."),
            PrimaryButtonText = m.T("Remove"),
            CloseButtonText = m.T("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        if (await d.ShowAsync() != ContentDialogResult.Primary) return false;
        m.RemoveNetwork(id);
        return true;
    }

    private void Fill(AppModel m, JsonObject c)
    {
        string S(string k) => c[k] is JsonValue v && v.TryGetValue<string>(out var s) ? s : "";
        bool B(string k, bool d) => c[k] is JsonValue v && v.TryGetValue<bool>(out var b) ? b : d;
        // the kind of an account stays what it is
        kind.SelectedIndex = S("type") switch { "lounge" => 1, "matrix" => 2, _ => 0 };
        kind.IsEnabled = false;
        autoconnect.IsChecked = B("autoconnect", true);
        name.Text = S("name");
        host.Text = S("host");
        tls.IsChecked = B("tls", true);
        port.Text = c["port"]?.ToString() is { Length: > 0 } p ? p : (tls.IsChecked == true ? "6697" : "6667");
        verifyTls.IsChecked = loungeVerify.IsChecked = B("verify_tls", true);
        nick.Text = S("nick");
        altNick.Text = S("alt_nick");
        username.Text = S("username");
        realname.Text = S("realname");
        saslUser.Text = S("sasl_user");
        channels.Text = string.Join(" ", (c["autojoin"] as JsonArray)?.Select(x => x?.GetValue<string>() ?? "") ?? Array.Empty<string>());
        url.Text = S("url");
        user.Text = S("user");
        homeserver.Text = S("homeserver");
        mxUser.Text = S("user");
        foreach (var b in new[] { serverPassword, saslPassword, password, mxPassword })
            b.PlaceholderText = m.T("Unchanged");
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

    /// <summary>A password: changed if one was typed (or always, for a new network).</summary>
    private void Secret(JsonObject o, string key, PasswordBox b)
    {
        if (!editing || b.Password.Length > 0) o[key] = b.Password;
    }

    private JsonObject? Irc()
    {
        if (string.IsNullOrWhiteSpace(host.Text) || string.IsNullOrWhiteSpace(nick.Text)) return null;
        var chans = new JsonArray();
        foreach (var c in channels.Text.Split(new[] { ' ', ',' }, StringSplitOptions.RemoveEmptyEntries))
            chans.Add(c);
        var o = new JsonObject
        {
            ["type"] = "irc",
            ["name"] = string.IsNullOrWhiteSpace(name.Text) ? host.Text.Trim() : name.Text.Trim(),
            ["host"] = host.Text.Trim(),
            ["port"] = int.TryParse(port.Text, out var p) ? p : (tls.IsChecked == true ? 6697 : 6667),
            ["tls"] = tls.IsChecked == true,
            ["verify_tls"] = verifyTls.IsChecked == true,
            ["nick"] = nick.Text.Trim(),
            ["alt_nick"] = altNick.Text.Trim(),
            ["username"] = username.Text.Trim(),
            ["realname"] = realname.Text.Trim(),
            ["sasl_user"] = saslUser.Text.Trim(),
            ["autojoin"] = chans,
        };
        Secret(o, "password", serverPassword);
        Secret(o, "sasl_password", saslPassword);
        return o;
    }

    private JsonObject? Matrix()
    {
        if (string.IsNullOrWhiteSpace(homeserver.Text)) return null;
        var o = new JsonObject
        {
            ["type"] = "matrix",
            ["name"] = homeserver.Text.Trim(),
            ["homeserver"] = homeserver.Text.Trim(),
            ["user"] = mxUser.Text.Trim(),
        };
        Secret(o, "password", mxPassword);
        // another server or user: signed in anew (the old session is someone else's)
        if (orig != null && (orig["homeserver"]?.ToString() != o["homeserver"]?.ToString()
                             || orig["user"]?.ToString() != o["user"]?.ToString()))
            o["session"] = "";
        return o;
    }

    private JsonObject? Lounge()
    {
        if (string.IsNullOrWhiteSpace(url.Text) || string.IsNullOrWhiteSpace(user.Text)) return null;
        var o = new JsonObject
        {
            ["type"] = "lounge",
            ["name"] = user.Text.Trim(),
            ["url"] = url.Text.Trim(),
            ["user"] = user.Text.Trim(),
            ["verify_tls"] = loungeVerify.IsChecked == true,
        };
        Secret(o, "password", password);
        if (orig != null && (orig["url"]?.ToString() != o["url"]?.ToString()
                             || orig["user"]?.ToString() != o["user"]?.ToString()))
            o["token"] = "";
        return o;
    }
}
