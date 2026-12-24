using System.Runtime.InteropServices.WindowsRuntime;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using SloppyBalloon.Model;
using uniffi.balloon_core;
using Panel = Microsoft.UI.Xaml.Controls.Panel;
using Style = Microsoft.UI.Xaml.Style;

namespace SloppyBalloon;

/// <summary>
/// The settings, as the other apps have them: appearance, text, the comic, notifications,
/// previews and files, privacy, the accounts (who is ignored, Matrix's keys), and about.
/// Each change is kept at once and the app follows it.
/// </summary>
internal sealed class SettingsWindow : Window
{
    private readonly AppModel model;
    private readonly ContentControl page = new() { HorizontalContentAlignment = HorizontalAlignment.Stretch };
    private readonly Dictionary<string, Func<UIElement>> pages = new();

    public SettingsWindow(AppModel model)
    {
        this.model = model;
        Title = model.T("Settings");
        SystemBackdrop = new MicaBackdrop();
        ExtendsContentIntoTitleBar = true;
        AppWindow.Resize(new Windows.Graphics.SizeInt32(820, 680));

        var nav = new NavigationView
        {
            PaneDisplayMode = NavigationViewPaneDisplayMode.Left,
            IsBackButtonVisible = NavigationViewBackButtonVisible.Collapsed,
            IsSettingsVisible = false,
            OpenPaneLength = 220,
            IsPaneToggleButtonVisible = false,
            Content = new ScrollViewer { Content = page, Padding = new Thickness(32, 8, 32, 32) },
        };
        void Add(string key, string title, string glyph, Func<UIElement> make)
        {
            pages[key] = make;
            nav.MenuItems.Add(new NavigationViewItem { Content = model.T(title), Tag = key, Icon = new FontIcon { Glyph = glyph } });
        }
        Add("general", "General", "\uE790", General);
        Add("text", "Text", "\uE8D2", Text);
        Add("comic", "Comic", "\uE8B9", Comic);
        Add("notifications", "Notifications", "\uEA8F", Notifications);
        Add("files", "Pictures and files", "\uE8B9", Files);
        Add("accounts", "Accounts", "\uE77B", Accounts);
        Add("about", "About", "\uE946", About);
        ((NavigationViewItem)nav.MenuItems[4]).Icon = new FontIcon { Glyph = "\uEB9F" };
        nav.SelectionChanged += (_, e) =>
        {
            if (e.SelectedItem is NavigationViewItem { Tag: string k }) Show(k);
        };

        var title = new TextBlock
        {
            Text = model.T("Settings"), Margin = new Thickness(16, 10, 0, 0),
            Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
        };
        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(36) });
        root.RowDefinitions.Add(new RowDefinition());
        root.Children.Add(title);
        Grid.SetRow(nav, 1);
        root.Children.Add(nav);
        Content = root;
        SetTitleBar(title);
        ApplyTheme();
        model.SettingChanged += k => { if (k == "color_scheme") ApplyTheme(); };
        nav.SelectedItem = nav.MenuItems[0];
    }

    private void ApplyTheme()
    {
        if (Content is FrameworkElement f)
            f.RequestedTheme = model.Str("color_scheme") switch
            {
                "light" => ElementTheme.Light,
                "dark" => ElementTheme.Dark,
                _ => ElementTheme.Default,
            };
    }

    public void Show(string key)
    {
        if (pages.TryGetValue(key, out var make)) page.Content = make();
    }

    // ------------------------------------------------------------ the pages

    private UIElement General()
    {
        var p = Page("General");
        Header(p, "Appearance");
        Choice(p, "color_scheme", "Colour scheme", ("system", "Follow the system"), ("light", "Light"), ("dark", "Dark"));
        var langs = new List<(string, string)> { ("auto", model.T("System")) };
        langs.AddRange(BalloonCoreMethods.Languages().Select(c => (c, BalloonCoreMethods.LanguageOf(c))));
        Choice(p, "language", "Language", langs.ToArray(), raw: true);
        Note(p, "A new language is used from the next start.");
        Header(p, "Channels");
        Choice(p, "default_view", "Show channels as", ("comic", "Comic"), ("text", "Text"));
        Choice(p, "joins", "Joins and parts", ("show", "Show"), ("compact", "Compact"), ("hide", "Hide"));
        Toggle(p, "show_motd", "Show the message of the day");
        Header(p, "Privacy");
        Toggle(p, "send_typing", "Let others see when I am typing");
        return p;
    }

    private UIElement Text()
    {
        var p = Page("Text");
        Toggle(p, "show_timestamps", "Show times");
        Toggle(p, "nick_colors", "Coloured nicknames");
        Toggle(p, "mirc_colors", "mIRC colours");
        Choice(p, "win_text_size", "Text size",
            new[] { ("0", model.T("System")), ("12", "12 pt"), ("13", "13 pt"), ("14", "14 pt"), ("16", "16 pt"), ("18", "18 pt") },
            raw: true, number: true);
        return p;
    }

    private UIElement Comic()
    {
        var p = Page("Comic");
        // my character: their faces, drawn by the core
        Header(p, "My character");
        p.Children.Add(Characters());
        Toggle(p, "announce_character", "Announce your character");
        Header(p, "Look");
        Choice(p, "comic_theme", "Paper", ComicPaper.All.Select(x => (x.Key, x.Name)).ToArray());
        Choice(p, "comic_dark", "Dark comic", ("system", "Follow the system"), ("dark", "Always"), ("light", "Never"));
        Choice(p, "comic_panels_per_row", "Panels per row",
            new[] { ("0", model.T("As many as fit")), ("1", "1"), ("2", "2"), ("3", "3"), ("4", "4") }, raw: true, number: true);
        var size = new NumberBox
        {
            Header = model.T("Lettering size"), Minimum = 8, Maximum = 16, SmallChange = 0.5,
            SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Inline, Value = model.ComicSize, Width = 200,
            HorizontalAlignment = HorizontalAlignment.Left,
        };
        size.ValueChanged += (_, e) =>
        {
            if (!double.IsNaN(e.NewValue)) model.Set("comic_font_size", JsonValue.Create(Math.Clamp(e.NewValue, 8, 16)));
        };
        p.Children.Add(size);
        var bgs = new List<(string, string)> { ("", model.T("As the art has it")) };
        bgs.AddRange(model.Art.Backgrounds().Select(b => (b, Capital(b))));
        Choice(p, "default_background", "Default background", bgs.ToArray(), raw: true);
        Toggle(p, "name_tags", "Name tags");
        Toggle(p, "extra_rules", "Extra mood rules");
        Note(p, "The characters come from Microsoft Comic Chat, released by Microsoft under the MIT licence. Sloppy Balloon is not made by Microsoft.");
        return p;
    }

    private UIElement Notifications()
    {
        var p = Page("Notifications");
        Toggle(p, "notifications", "Notify when someone mentions you");
        Toggle(p, "notify_queries", "Notify on private messages");
        Header(p, "Highlight words");
        Note(p, "Besides your nickname, these words count as a mention. One per line.");
        var words = new TextBox
        {
            AcceptsReturn = true, TextWrapping = TextWrapping.Wrap, MinHeight = 100, MaxWidth = 420,
            HorizontalAlignment = HorizontalAlignment.Left, Text = string.Join("\r", model.List("highlight_words")),
        };
        words.LostFocus += (_, _) =>
        {
            var list = words.Text.Split('\r', '\n').Select(w => w.Trim()).Where(w => w.Length > 0).Distinct();
            model.Set("highlight_words", new JsonArray(list.Select(w => (JsonNode)JsonValue.Create(w)!).ToArray()));
        };
        p.Children.Add(words);
        return p;
    }

    private UIElement Files()
    {
        var p = Page("Pictures and files");
        Header(p, "Previews");
        Toggle(p, "image_previews", "Show pictures");
        Toggle(p, "link_previews", "Show link previews");
        Note(p, "To show a preview, Sloppy Balloon fetches the link. That tells the site that you saw it, so previews are off unless you turn them on.");
        Header(p, "Sending files");
        Choice(p, "upload_host", "File host", ("catbox", "catbox.moe"), ("litterbox", "Litterbox (temporary)"));
        Choice(p, "litterbox_time", "Litterbox keeps files for",
            new[] { "1h", "12h", "24h", "72h" }.Select(t => (t, $"{t[..^1]} {model.T("hours")}")).ToArray(), raw: true);
        Note(p, "Networks of The Lounge use its own uploader when the server allows it; other IRC networks use this file host. Anyone with the link can open the file. Matrix sends files through your own server.");
        return p;
    }

    private UIElement Accounts()
    {
        var p = Page("Accounts");
        foreach (var cfg in model.Configs)
        {
            var id = cfg["id"]?.GetValue<string>() ?? "";
            var type = cfg["type"]?.GetValue<string>() ?? "irc";
            Header(p, cfg["name"]?.GetValue<string>() is { Length: > 0 } n ? n : id, raw: true);
            var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            var edit = new Button { Content = model.T("Edit…") };
            edit.Click += async (_, _) =>
            {
                if (await NetworkDialog.Edit(model, id, Content.XamlRoot)) Show("accounts");
            };
            var remove = new Button { Content = model.T("Remove…") };
            remove.Click += async (_, _) =>
            {
                if (await NetworkDialog.ConfirmRemove(model, id, Content.XamlRoot)) Show("accounts");
            };
            row.Children.Add(edit);
            row.Children.Add(remove);
            p.Children.Add(row);
            if (type == "irc")
            {
                var masks = (cfg["ignore"] as JsonArray)?.Select(x => x?.GetValue<string>() ?? "").Where(x => x.Length > 0).ToList() ?? new();
                p.Children.Add(Label(masks.Count == 0 ? model.T("Nobody is ignored.") : model.T("Ignored:")));
                foreach (var mask in masks)
                {
                    var r = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
                    r.Children.Add(new TextBlock { Text = mask, VerticalAlignment = VerticalAlignment.Center, MinWidth = 240 });
                    var b = new HyperlinkButton { Content = model.T("Remove") };
                    b.Click += (_, _) =>
                    {
                        model.SetIgnored(id, mask, false);
                        Show("accounts");
                    };
                    r.Children.Add(b);
                    p.Children.Add(r);
                }
            }
            if (type == "matrix") p.Children.Add(MatrixKeys(id));
        }
        if (model.Configs.Count == 0) Note(p, "No networks yet.");
        return p;
    }

    /// <summary>A Matrix account's keys: recovery, and whether this device is verified.</summary>
    private UIElement MatrixKeys(string id)
    {
        var box = new StackPanel { Spacing = 8 };
        var sec = model.SecurityOf(id);
        var state = sec?.Recovery switch
        {
            "enabled" => model.T("Recovery is set up."),
            "incomplete" => model.T("Recovery is set up, but this device does not have the keys yet."),
            "disabled" => model.T("Recovery is not set up: if you lose your devices, you lose your encrypted messages."),
            _ => model.T("Recovery: not known yet."),
        };
        box.Children.Add(Label(state));
        box.Children.Add(Label(sec?.Verified == true ? model.T("This device is verified.") : model.T("This device is not verified yet.")));
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        if (sec?.Recovery == "disabled")
        {
            var b = new Button { Content = model.T("Set Up Recovery") };
            b.Click += (_, _) => model.Matrix(id)?.EnableRecovery();
            row.Children.Add(b);
        }
        if (sec?.Recovery == "incomplete" || sec?.Verified == false)
        {
            var key = new Button { Content = model.T("Enter Recovery Key…") };
            key.Click += async (_, _) => await MatrixDialogs.EnterKey(model, id, Content.XamlRoot);
            row.Children.Add(key);
            var verify = new Button { Content = model.T("Verify with Another Device") };
            verify.Click += (_, _) => model.Matrix(id)?.VerifySelf();
            row.Children.Add(verify);
        }
        box.Children.Add(row);
        return box;
    }

    private UIElement About()
    {
        var p = Page("About");
        var v = typeof(SettingsWindow).Assembly.GetName().Version;
        p.Children.Add(Label($"{model.T("Version")}: {v?.ToString(3)}"));
        p.Children.Add(Label($"{model.T("Core")}: {BalloonCoreMethods.CoreVersion()}"));
        p.Children.Add(new HyperlinkButton
        {
            Content = model.T("Website"), NavigateUri = new Uri("https://sebastius.github.io/SloppyBalloon/"),
            Padding = new Thickness(0),
        });
        Note(p, "The characters come from Microsoft Comic Chat, released by Microsoft under the MIT licence. Sloppy Balloon is not made by Microsoft.");
        Note(p, "Lettering: Comic Relief, under the SIL Open Font License.");
        return p;
    }

    // ------------------------------------------------------------ my character

    private UIElement Characters()
    {
        var grid = new GridView { SelectionMode = ListViewSelectionMode.Single, MaxHeight = 330 };
        var me = model.Str("my_character");
        var renderer = model.Renderer(false, model.Art.DefaultBackground());
        foreach (var name in model.Art.Names())
        {
            var img = new Image { Width = 72, Height = 72 };
            var cell = new StackPanel { Width = 84, Spacing = 2, Tag = name };
            cell.Children.Add(img);
            cell.Children.Add(new TextBlock
            {
                Text = Capital(name), HorizontalAlignment = HorizontalAlignment.Center,
                Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
            });
            grid.Items.Add(cell);
            if (name == me) grid.SelectedItem = cell;
            _ = Face(renderer, name, img);
        }
        grid.SelectionChanged += (_, _) =>
        {
            if (grid.SelectedItem is StackPanel { Tag: string n } && n != model.Str("my_character"))
                model.Set("my_character", JsonValue.Create(n));
        };
        return grid;
    }

    private async Task Face(ComicRenderer r, string name, Image img)
    {
        try
        {
            var px = (uint)Math.Round(72 * (Content?.XamlRoot?.RasterizationScale ?? 1));
            var d = await Task.Run(() => r.Portrait(name, px, px, 1.0));
            if (d == null) return;
            var bmp = new WriteableBitmap((int)d.Width, (int)d.Height);
            using (var s = bmp.PixelBuffer.AsStream()) s.Write(d.Bgra, 0, d.Bgra.Length);
            bmp.Invalidate();
            img.Source = bmp;
        }
        catch (Exception e)
        {
            App.Log(e);
        }
    }

    // ------------------------------------------------------------ helpers

    private StackPanel Page(string title)
    {
        var p = new StackPanel { Spacing = 12, MaxWidth = 640, HorizontalAlignment = HorizontalAlignment.Left };
        p.Children.Add(new TextBlock
        {
            Text = model.T(title), Margin = new Thickness(0, 0, 0, 4),
            Style = (Style)Application.Current.Resources["TitleTextBlockStyle"],
        });
        return p;
    }

    private void Header(Panel p, string text, bool raw = false) =>
        p.Children.Add(new TextBlock
        {
            Text = raw ? text : model.T(text), Margin = new Thickness(0, 12, 0, 0),
            Style = (Style)Application.Current.Resources["BodyStrongTextBlockStyle"],
        });

    private void Note(Panel p, string text) =>
        p.Children.Add(new TextBlock
        {
            Text = model.T(text), TextWrapping = TextWrapping.Wrap, Opacity = 0.7,
            Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
        });

    private static TextBlock Label(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };

    private void Toggle(Panel p, string key, string label)
    {
        var t = new ToggleSwitch { Header = model.T(label), IsOn = model.Bool(key) };
        t.Toggled += (_, _) => model.Set(key, JsonValue.Create(t.IsOn));
        p.Children.Add(t);
    }

    private void Choice(Panel p, string key, string label, params (string, string)[] options) =>
        Choice(p, key, label, options, raw: false);

    private void Choice(Panel p, string key, string label, (string Value, string Text)[] options, bool raw, bool number = false)
    {
        var c = new ComboBox { Header = model.T(label), MinWidth = 260 };
        foreach (var (_, text) in options) c.Items.Add(raw ? text : model.T(text));
        var now = number ? ((int)model.Num(key)).ToString() : model.Str(key);
        var i = Array.FindIndex(options, o => o.Value == now);
        c.SelectedIndex = i >= 0 ? i : 0;
        c.SelectionChanged += (_, _) =>
        {
            if (c.SelectedIndex < 0) return;
            var v = options[c.SelectedIndex].Value;
            model.Set(key, number ? JsonValue.Create(int.Parse(v)) : JsonValue.Create(v));
        };
        p.Children.Add(c);
    }

    private static string Capital(string s) => s.Length == 0 ? s : char.ToUpperInvariant(s[0]) + s[1..];
}
