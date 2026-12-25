using System.Text.Json.Nodes;
using DispatcherQueueTimer = Microsoft.UI.Dispatching.DispatcherQueueTimer;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media.Imaging;
using System.Runtime.InteropServices.WindowsRuntime;
using SloppyBalloon.Model;
using Windows.System;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;
using System.Text.RegularExpressions;

namespace SloppyBalloon;

public sealed partial class MainWindow : Window
{
    private readonly AppModel model;
    private ulong? shown;

    public MainWindow()
    {
        InitializeComponent();
        ExtendsContentIntoTitleBar = true;
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "SloppyBalloon.ico"));
        SetTitleBar(TitleBar);
        // a good size, in the middle of the screen's work area (not under the taskbar)
        var area = Microsoft.UI.Windowing.DisplayArea.GetFromWindowId(AppWindow.Id,
            Microsoft.UI.Windowing.DisplayAreaFallback.Primary).WorkArea;
        model = new AppModel(DispatcherQueue);
        // the size of last time (as the other apps keep it), in the middle of the work area
        var geo = model.Get("window") as System.Text.Json.Nodes.JsonObject;
        int Geo(string k, int d) => geo?[k] is System.Text.Json.Nodes.JsonValue v && v.TryGetValue<double>(out var x) && x >= 300 ? (int)x : d;
        var (w, h) = (Math.Min(Geo("width", 1100), area.Width - 40), Math.Min(Geo("height", 760), area.Height - 40));
        AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(
            area.X + (area.Width - w) / 2, area.Y + (area.Height - h) / 2, w, h));
        if (geo?["maximized"] is System.Text.Json.Nodes.JsonValue m && m.TryGetValue<bool>(out var max) && max
            && AppWindow.Presenter is Microsoft.UI.Windowing.OverlappedPresenter op)
            op.Maximize();
        AppWindow.Closing += (_, _) => KeepGeometry();

        ApplyTheme();
        model.SettingChanged += OnSetting;
        model.MatrixNews += OnMatrixNews;
        model.MembersChanged += b => { if (b == shown) ShowMembers(); };
        model.Typing += (b, nicks) => { if (b == shown) ShowTyping(nicks); };
        model.LineHeard += Notify;
        Notifier.Opened += b => DispatcherQueue.TryEnqueue(() =>
        {
            if (model.Buffers.FirstOrDefault(x => x.Id == b) is { } item) BufferList.SelectedItem = item;
            Activate();
        });
        InputBox.TextChanged += OnInputChanged;
        InputBox.PreviewKeyDown += OnInputPreviewKey;
        ToolTipService.SetToolTip(MembersToggle, model.T("Members"));
        ToolTipService.SetToolTip(AttachButton, model.T("Send a File…"));
        model.SignInFailed += (id, text) =>
        {
            StatusBar.Title = model.Configs.FirstOrDefault(c => c["id"]?.ToString() == id)?["name"]?.ToString() ?? "";
            StatusBar.Message = text;
            StatusBar.Severity = InfoBarSeverity.Error;
            var again = new Button { Content = model.T("Sign In Again") };
            again.Click += (_, _) => { StatusBar.IsOpen = false; model.SignInAgain(id); };
            StatusBar.ActionButton = again;
            StatusBar.IsOpen = true;
        };
        model.NetworkStatus += n =>
        {
            if (shown is { } b && model.Buffers.FirstOrDefault(x => x.Id == b) is { IsServer: true } item && item.Network == n) Show(b);
        };
        Activated += (_, e) =>
        {
            model.Active = e.WindowActivationState != WindowActivationState.Deactivated;
            if (model.Active && shown is { } b) model.Opened(b);
        };
        Closed += (_, _) => settingsWindow?.Close();
        ToolTipService.SetToolTip(SettingsButton, model.T("Settings"));
        ToolTipService.SetToolTip(MoreButton, model.T("More"));
        AddText.Text = model.T("Add a Network");
        BufferTitle.Text = model.T("No channel");
        ComicText.Text = model.T("Comic");
        ShowView();
        BufferList.ItemsSource = model.Buffers;
        model.BufferChanged += b => { if (b == shown) Show(b); };
        model.WantOpen += b =>
        {
            if (model.Buffers.FirstOrDefault(x => x.Id == b) is { } item) BufferList.SelectedItem = item;
        };
        // the buffer of last time, else the first that comes, until the user picks one
        var last = model.Value("last_buffer") as System.Text.Json.Nodes.JsonArray;
        model.Buffers.CollectionChanged += (_, e) =>
        {
            if (e.NewItems == null) return;
            foreach (BufferItem b in e.NewItems)
            {
                if (picked || last is not { Count: 2 }) break;
                if (model.ConfigIdOf(b.Id) == last[0]?.ToString() && b.info.Name == last[1]?.ToString())
                {
                    picked = true;
                    BufferList.SelectedItem = b;
                }
            }
            if (BufferList.SelectedItem == null && model.Buffers.FirstOrDefault(x => !x.IsServer) is { } first)
                BufferList.SelectedItem = first;
        };
        model.Status += (account, text, error) =>
        {
            StatusBar.ActionButton = null;
            StatusBar.Title = account;
            StatusBar.Message = text;
            StatusBar.Severity = error ? InfoBarSeverity.Error : InfoBarSeverity.Informational;
            StatusBar.IsOpen = !string.IsNullOrEmpty(text);
        };
        // at the top of the text: older messages, where there are (Matrix, The Lounge)
        LineList.Loaded += (_, _) =>
        {
            if (FindScroller(LineList) is { } sv)
                sv.ViewChanged += (_, _) =>
                {
                    if (sv.VerticalOffset < 40 && sv.ScrollableHeight > 0 && shown is { } b) model.More(b);
                };
        };
        model.Start();
        // no networks yet: ask for one, once the window is there (a dialog needs it)
        if (model.Configs.Count == 0 && Content is FrameworkElement root)
            root.Loaded += (_, _) => OnAddNetwork(this, new RoutedEventArgs());
    }

    private bool picked;

    private void OnBufferSelected(object sender, SelectionChangedEventArgs e)
    {
        try
        {
            if (BufferList.SelectedItem is not BufferItem b) return;
            if (Content.XamlRoot is { } root && FocusManager.GetFocusedElement(root) is ListViewItem) picked = true;
            Show(b.Id);
        }
        catch (Exception x)
        {
            App.Log(x);
        }
    }

    private void Show(ulong buffer)
    {
        shown = buffer;
        ReadLook();
        var item = model.Buffers.FirstOrDefault(x => x.Id == buffer);
        BufferTitle.Text = item?.Name ?? "";
        BufferTopic.Text = item is { IsServer: true } ? model.StatusOf(item.Network) : item?.Topic ?? "";
        BufferTopic.Visibility = string.IsNullOrEmpty(BufferTopic.Text) ? Visibility.Collapsed : Visibility.Visible;
        ComicToggle.IsEnabled = item is { IsServer: false };
        ComicToggle.IsChecked = model.ShowsComic(buffer);
        ShowView();
        ComicGrid.Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(
            ComicPaper.Named(model.Str("comic_theme")).Page(ComicIsDark()));
        var lines = model.Lines(buffer);
        LineList.ItemsSource = lines;
        if (lines.Count > 0) LineList.ScrollIntoView(lines[^1]);
        if (shownComic != null) shownComic.Panels.CollectionChanged -= OnPanelsChanged;
        var comic = model.Comic(buffer);
        shownComic = comic;
        comic.Panels.CollectionChanged += OnPanelsChanged;
        SizeCells();
        ComicGrid.ItemsSource = comic.Panels;
        ComicToEnd();
        InputBox.IsEnabled = SendButton.IsEnabled = true;
        AttachButton.IsEnabled = item is { IsServer: false };
        InputBox.PlaceholderText = item == null ? "" : model.T("Message") + " " + item.Name;
        model.Opened(buffer);
        Notifier.Clear(buffer);
        ShowMembers();
        ShowTyping(Array.Empty<string>());
        completing = null;
        historyAt = -1;
        InputBox.Focus(FocusState.Programmatic);
#if DEBUG
        // --say TEXT: said in the first channel shown, once it is joined (to try sending)
        var args = Environment.GetCommandLineArgs();
        var i = Array.IndexOf(args, "--say");
        if (i > 0 && i + 1 < args.Length && item is { IsServer: false } && !said)
        {
            said = true;
            var text = args[i + 1];
            var timer = DispatcherQueue.CreateTimer();
            timer.Interval = TimeSpan.FromSeconds(3);
            timer.IsRepeating = false;
            timer.Tick += (_, _) => model.Input(buffer, text);
            timer.Start();
        }
#endif
    }

#if DEBUG
    private bool said;
#endif

    // ------------------------------------------------------------ the comic

    /// <summary>The side of a panel, as wide as the view allows in whole columns.</summary>
    private double side = 320;

    private ComicBuf? shownComic;

    /// <summary>A new panel: in sight if the user was at the end (not reading back).</summary>
    private void OnPanelsChanged(object? sender, System.Collections.Specialized.NotifyCollectionChangedEventArgs e)
    {
        if (e.Action != System.Collections.Specialized.NotifyCollectionChangedAction.Add || shownComic == null) return;
        var sv = FindScroller(ComicGrid);
        if (sv != null && sv.VerticalOffset < sv.ScrollableHeight - side) return;
        ComicToEnd();
    }

    /// <summary>The comic at its end, once the grid has laid its panels out at their size
    /// (before that it would scroll past them).</summary>
    private void ComicToEnd()
    {
        DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            SizeCells();
            ComicGrid.UpdateLayout();
            // the last panel brought into view first: with cells of a new size the scroller's
            // height is only right once the panels near the end are laid out
            if (ComicGrid.Items.Count > 0) ComicGrid.ScrollIntoView(ComicGrid.Items[^1], ScrollIntoViewAlignment.Leading);
            ComicGrid.UpdateLayout();
            if (FindScroller(ComicGrid) is { } sv) sv.ChangeView(null, sv.ScrollableHeight, null, true);
        });
    }

    private static ScrollViewer? FindScroller(DependencyObject d)
    {
        if (d is ScrollViewer s) return s;
        for (int i = 0; i < Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChildrenCount(d); i++)
            if (FindScroller(Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChild(d, i)) is { } f) return f;
        return null;
    }

    private void OnViewToggled(object sender, RoutedEventArgs e)
    {
        if (shown is { } b) model.SetShowsComic(b, ComicToggle.IsChecked == true);
        ShowView();
    }

    private void ShowView()
    {
        var comic = ComicToggle.IsChecked == true;
        ComicGrid.Visibility = comic ? Visibility.Visible : Visibility.Collapsed;
        LineList.Visibility = comic ? Visibility.Collapsed : Visibility.Visible;
        // a list that was hidden did not follow: at its end once it shows
        if (!comic)
            DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
            {
                if (LineList.Items.Count > 0) LineList.ScrollIntoView(LineList.Items[^1]);
            });
        else ComicToEnd();
    }

    private void OnComicResized(object sender, SizeChangedEventArgs e)
    {
        Resize(e.NewSize.Width, false);
    }

    private void Resize(double viewWidth, bool always)
    {
        const double gap = 8, padding = 32, wanted = 340;
        var width = viewWidth - padding - 36; // the scroll bar, and the cells' rounding
        var per = (int)model.Num("comic_panels_per_row");
        var cols = per > 0 ? per : Math.Max(1, (int)(width / wanted));
        ComicCols = cols;
        var s = Math.Floor(width / cols - gap);
        if (Math.Abs(s - side) < 1 && !always) return;
        side = Math.Max(120, s);
        SizeCells();
        // drawn again at the new size
        if (ComicGrid.ItemsSource is System.Collections.IList items && items.Count > 0)
        {
            ComicGrid.ItemsSource = null;
            ComicGrid.ItemsSource = items;
            ComicToEnd();
        }
    }

    /// <summary>The grid's cells as big as a panel (the grid may be made anew after a resize).</summary>
    private void SizeCells()
    {
        if (ComicGrid.ItemsPanelRoot is ItemsWrapGrid g && (double.IsNaN(g.ItemWidth) || Math.Abs(g.ItemWidth - (side + 8)) > 0.5))
        {
            g.ItemWidth = side + 8;
            g.ItemHeight = side + 8;
        }
    }

    /// <summary>A panel came into view: drawn by the core, off the UI thread.</summary>
    private async void OnPanelShown(ListViewBase sender, ContainerContentChangingEventArgs args)
    {
        if (args.InRecycleQueue || args.Item is not PanelItem p || args.ItemContainer.ContentTemplateRoot is not Image img)
            return;
        img.Width = img.Height = side;
        img.Source = null;
        var px = (uint)Math.Round(side * (Content.XamlRoot?.RasterizationScale ?? 1));
        var dark = ComicIsDark();
        try
        {
            var renderer = model.Renderer(dark, shown is { } b ? model.Background(b) : model.Art.DefaultBackground());
            // a picture's panel: the picture once it came (asked for here, the first time)
            uniffi.balloon_core.Picture? picture = null;
            var loading = false;
            if (p.Panel.Kind == "image")
            {
                picture = model.Preview(p.Panel.Url)?.Picture;
                loading = model.PreviewPending(p.Panel.Url);
            }
            var d = await Task.Run(() => renderer.Panel(p.Panel, px, px, picture, loading));
            // still the same panel in that place (containers are reused while scrolling)
            if (d == null || args.ItemContainer.Content != p) return;
            var bmp = new WriteableBitmap((int)d.Width, (int)d.Height);
            using (var stream = bmp.PixelBuffer.AsStream()) stream.Write(d.Bgra, 0, d.Bgra.Length);
            bmp.Invalidate();
            img.Source = bmp;
            img.Tag = (p.Panel, d.Links);
            img.Tapped -= OnPanelTapped;
            img.Tapped += OnPanelTapped;
        }
        catch (Exception x)
        {
            App.Log(x);
        }
    }

    /// <summary>A panel clicked: a link in it opened, or its picture.</summary>
    private void OnPanelTapped(object sender, TappedRoutedEventArgs e)
    {
        if (sender is not Image { Tag: (uniffi.balloon_core.Panel panel, uniffi.balloon_core.LinkArea[] links) } img) return;
        var at = e.GetPosition(img);
        // the core's links are in panel units: 252 to a side
        var (x, y) = (at.X * 252 / img.ActualWidth, at.Y * 252 / img.ActualHeight);
        var hit = links.FirstOrDefault(l => x >= l.X - 2 && x <= l.X + l.W + 2 && y >= l.Y - 2 && y <= l.Y + l.H + 2);
        var url = hit?.Url ?? (panel.Kind == "image" ? panel.Url : null);
        if (url != null) OpenUrl(url);
    }

    private void OpenUrl(string url)
    {
        if (url.StartsWith(AppModel.MediaPrefix)) model.OpenMedia(url);
        else if (Uri.TryCreate(url.StartsWith("www.") ? "https://" + url : url, UriKind.Absolute, out var u) && u.Scheme is "http" or "https")
            _ = Launcher.LaunchUriAsync(u);
    }

    private void OnInputKey(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter)
        {
            e.Handled = true;
            OnSend(sender, new RoutedEventArgs());
        }
    }

    private void OnSend(object sender, RoutedEventArgs e)
    {
        if (shown is not { } b || string.IsNullOrWhiteSpace(InputBox.Text)) return;
        var text = InputBox.Text;
        StopTyping();
        model.Input(b, text);
        if (sent.Count == 0 || sent[^1] != text) sent.Add(text);
        if (sent.Count > 100) sent.RemoveAt(0);
        historyAt = -1;
        SetInput("");
    }

    private async void OnAddNetwork(object sender, RoutedEventArgs e)
    {
        try
        {
            if (await NetworkDialog.Add(model, Content.XamlRoot) is JsonObject cfg) model.AddNetwork(cfg);
        }
        catch (Exception x)
        {
            // an async void that throws takes the app down: kept in the log instead
            App.Log(x);
        }
    }

    // ------------------------------------------------------------ settings

    private SettingsWindow? settingsWindow;

    private void OnSettings(object sender, RoutedEventArgs e) => OpenSettings(null);

    private void OpenSettings(string? page)
    {
        if (settingsWindow == null)
        {
            settingsWindow = new SettingsWindow(model);
            settingsWindow.Closed += (_, _) => settingsWindow = null;
        }
        if (page != null) settingsWindow.Show(page);
        settingsWindow.Activate();
    }

    private bool ComicIsDark() =>
        model.ComicDark(((FrameworkElement)Content).ActualTheme == ElementTheme.Dark);

    private void ApplyTheme()
    {
        if (Content is FrameworkElement f)
            f.RequestedTheme = model.Str("color_scheme") switch
            {
                "light" => ElementTheme.Light,
                "dark" => ElementTheme.Dark,
                _ => ElementTheme.Default,
            };
        var size = model.Num("win_text_size");
        LineList.FontSize = size > 0 ? size : 14;
    }

    /// <summary>A setting changed: what shows it, anew.</summary>
    private void OnSetting(string key)
    {
        switch (key)
        {
            case "color_scheme" or "win_text_size":
                ApplyTheme();
                if (shown is { } b0) Show(b0);
                break;
            case "comic_panels_per_row":
                Resize(ComicGrid.ActualWidth, true);
                break;
            case "comic_font_size" or "comic_theme" or "comic_dark" or "name_tags" or "default_background"
                or "backgrounds" or "extra_rules" or "my_character" or "joins" or "mirc_colors" or "nick_colors"
                or "show_timestamps" or "show_motd" or "image_previews" or "link_previews":
                if (shown is { } b) Show(b);
                break;
        }
    }

    // ------------------------------------------------------------ a buffer's menu

    private void OnBufferRightTapped(object sender, RightTappedRoutedEventArgs e)
    {
        if ((e.OriginalSource as FrameworkElement)?.DataContext is not BufferItem b) return;
        Menu(b).ShowAt(BufferList, e.GetPosition(BufferList));
        e.Handled = true;
    }

    private void OnMore(object sender, RoutedEventArgs e)
    {
        if (shown is { } id && model.Buffers.FirstOrDefault(x => x.Id == id) is { } b)
            Menu(b).ShowAt(MoreButton);
        else
        {
            var f = new MenuFlyout();
            Item(f.Items, "Settings", "\uE713", () => OpenSettings(null));
            f.ShowAt(MoreButton);
        }
    }

    private MenuFlyout Menu(BufferItem b)
    {
        var f = new MenuFlyout();
        var items = f.Items;
        var cid = model.ConfigIdOf(b.Id);
        if (b.IsServer)
        {
            if (cid != null)
            {
                var on = model.IsConnected(cid);
                Item(items, on ? "Disconnect" : "Connect", on ? "\uE8CD" : "\uE8CE", () => model.Connect(cid, !on));
            }
            Item(items, "Join a Channel…", "\uE710", () => _ = JoinChannel(b));
            if (!model.IsMatrix(b.Id))
                Item(items, "Open a Conversation…", "\uE8BD", () => _ = OpenQuery(b));
            if (cid != null)
            {
                items.Add(new MenuFlyoutSeparator());
                if (model.IsMatrixAccount(cid))
                    Item(items, "Sign In Again", "\uE8D7", () => model.SignInAgain(cid));
                Item(items, "Edit Network…", "\uE70F", () => _ = Guard(() => NetworkDialog.Edit(model, cid, Content.XamlRoot)));
                Item(items, "Remove Network…", "\uE74D", () => _ = Guard(() => NetworkDialog.ConfirmRemove(model, cid, Content.XamlRoot)));
            }
        }
        else
        {
            if (b.IsChannel)
                Item(items, "Change Topic…", "\uE8BD", () => _ = ChangeTopic(b));
            var comic = model.ShowsComic(b.Id);
            Item(items, comic ? "Show as Text" : "Show as Comic", comic ? "\uE8D2" : "\uE8B9", () =>
            {
                model.SetShowsComic(b.Id, !comic);
                if (shown == b.Id) Show(b.Id);
            });
            var bg = new MenuFlyoutSubItem { Text = model.T("Background"), Icon = new FontIcon { Glyph = "\uE91B" } };
            var now = model.Background(b.Id);
            foreach (var name in model.Art.Backgrounds())
            {
                var n = name;
                var it = new ToggleMenuFlyoutItem { Text = char.ToUpperInvariant(n[0]) + n[1..], IsChecked = n == now };
                it.Click += (_, _) =>
                {
                    model.SetPerBuffer("backgrounds", b.Id, n);
                    if (shown == b.Id) Show(b.Id);
                };
                bg.Items.Add(it);
            }
            items.Add(bg);
            var muted = model.IsMuted(b.Id);
            Item(items, muted ? "Unmute" : "Mute", muted ? "\uE767" : "\uE74F", () => model.SetMuted(b.Id, !muted));
            items.Add(new MenuFlyoutSeparator());
            Item(items, "Clear", "\uE894", () => model.Input(b.Id, "/clear"));
            Item(items, b.IsChannel ? "Leave" : "Close", "\uE711", () => model.Close(b.Id));
        }
        items.Add(new MenuFlyoutSeparator());
        Item(items, "Settings", "\uE713", () => OpenSettings(null));
        return f;
    }

    private void Item(IList<MenuFlyoutItemBase> to, string text, string glyph, Action click)
    {
        var it = new MenuFlyoutItem { Text = model.T(text), Icon = new FontIcon { Glyph = glyph } };
        it.Click += (_, _) => click();
        to.Add(it);
    }

    /// <summary>An async step from a menu: what goes wrong is logged, not the end of the app.</summary>
    private static async Task Guard(Func<Task> step)
    {
        try
        {
            await step();
        }
        catch (Exception e)
        {
            App.Log(e);
        }
    }

    /// <summary>A line of text asked for; null if the user cancelled.</summary>
    private async Task<string?> Ask(string title, string label, string text = "", string placeholder = "")
    {
        var box = new TextBox { Header = model.T(label), Text = text, PlaceholderText = placeholder, MinWidth = 360 };
        var d = new ContentDialog
        {
            XamlRoot = Content.XamlRoot, Title = model.T(title), Content = box,
            PrimaryButtonText = model.T("OK"), CloseButtonText = model.T("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        box.Loaded += (_, _) => box.Focus(FocusState.Programmatic);
        return await d.ShowAsync() == ContentDialogResult.Primary ? box.Text : null;
    }

    private async Task JoinChannel(BufferItem on)
    {
        // the network's server buffer: its channel list, or its rooms
        var server = model.Buffers.FirstOrDefault(x => x.IsServer && x.Network == on.Network) ?? on;
        await JoinDialog.Show(model, server, Content.XamlRoot);
    }

    private async Task OpenQuery(BufferItem on)
    {
        if (await Ask("Open a Conversation", "Nickname") is { Length: > 0 } nick)
            model.Input(on.Id, "/query " + nick.Trim());
    }

    private async Task ChangeTopic(BufferItem b)
    {
        if (await Ask("Change Topic", "Topic", b.Topic) is { } t)
            model.Input(b.Id, "/topic " + t);
    }

    // ------------------------------------------------------------ Matrix

    private VerifyDialog? verifying;

    private async void OnMatrixNews(string id, uniffi.balloon_core.MatrixEvent e)
    {
        try
        {
            switch (e)
            {
                case uniffi.balloon_core.MatrixEvent.Verification v:
                    if (verifying == null)
                    {
                        verifying = new VerifyDialog(model) { XamlRoot = Content.XamlRoot };
                        verifying.Update(id, v);
                        var d = verifying;
                        await d.ShowAsync();
                        verifying = null;
                    }
                    else verifying.Update(id, v);
                    break;
                case uniffi.balloon_core.MatrixEvent.RecoveryKey k:
                    await MatrixDialogs.ShowKey(model, k.Key, Content.XamlRoot);
                    break;
                case uniffi.balloon_core.MatrixEvent.Security { Recovery: "incomplete", Verified: false }:
                    // a new device without the keys: say how to get them, once
                    if (!askedKeys.Add(id)) break;
                    StatusBar.Title = model.MatrixAccounts().FirstOrDefault(x => x.Item1 == id).Item2;
                    StatusBar.Message = model.T("This device cannot read your encrypted messages yet: verify it with another device, or enter your recovery key.");
                    StatusBar.Severity = InfoBarSeverity.Warning;
                    var unlock = new Button { Content = model.T("Unlock…") };
                    unlock.Click += (_, _) => { StatusBar.IsOpen = false; OpenSettings("accounts"); };
                    StatusBar.ActionButton = unlock;
                    StatusBar.IsOpen = true;
                    break;
                case uniffi.balloon_core.MatrixEvent.Invited inv:
                    StatusBar.Title = inv.Room;
                    StatusBar.Message = model.T("{inviter} invited you.").Replace("{inviter}", inv.Inviter);
                    StatusBar.Severity = InfoBarSeverity.Informational;
                    var accept = new Button { Content = model.T("Join") };
                    accept.Click += (_, _) => { StatusBar.IsOpen = false; model.Matrix(id)?.AcceptInvite(inv.Buffer); };
                    StatusBar.ActionButton = accept;
                    StatusBar.IsOpen = true;
                    break;
            }
        }
        catch (Exception x)
        {
            App.Log(x);
        }
    }

    private readonly HashSet<string> askedKeys = new();

    // ------------------------------------------------------------ the text

    private bool timestamps = true, nickColors = true, mircColors = true;

    private void ReadLook()
    {
        timestamps = model.Bool("show_timestamps");
        nickColors = model.Bool("nick_colors");
        mircColors = model.Bool("mirc_colors");
    }

    private static readonly Regex Url = new(@"\b(?:https?://|www\.)[^\s<>""']+[^\s<>""'.,;:!?)\]]", RegexOptions.IgnoreCase);

    /// <summary>A row of the text came into view: its words with IRC's formatting and links.</summary>
    private void OnLineShown(ListViewBase sender, ContainerContentChangingEventArgs args)
    {
        if (args.InRecycleQueue || args.Item is not LineItem row || args.ItemContainer.ContentTemplateRoot is not Grid g)
            return;
        try
        {
            var time = (TextBlock)g.Children[0];
            var text = (RichTextBlock)g.Children[1];
            time.Text = row.Time();
            time.Visibility = timestamps ? Visibility.Visible : Visibility.Collapsed;
            g.Background = row.Highlight
                ? new SolidColorBrush(Microsoft.UI.ColorHelper.FromArgb(48, 0xF2, 0xC2, 0x00))
                : null;
            text.Opacity = row.Opacity;
            text.Blocks.Clear();
            var p = new Paragraph();
            if (row.IsFold) Fold(p, row);
            else
            {
                if (row.Nick.Length > 0)
                {
                    var nick = new Run { Text = row.Nick, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold };
                    if (nickColors) nick.Foreground = new SolidColorBrush(LineItem.NickColor(row.Nick));
                    p.Inlines.Add(nick);
                    p.Inlines.Add(new Run { Text = "  " });
                }
                Words(p.Inlines, row.Words);
            }
            text.Blocks.Add(p);
            foreach (var url in row.Previews(model.Bool("image_previews"), model.Bool("link_previews")))
                if (PreviewBlock(url) is { } block) text.Blocks.Add(block);
        }
        catch (Exception x)
        {
            App.Log(x);
        }
    }

    /// <summary>A picture or a page's card under a row (null: none, or not yet: asked for).</summary>
    private Paragraph? PreviewBlock(string url)
    {
        var media = url.StartsWith(AppModel.MediaPrefix);
        var link = !media && !AppModel.ImageLinks(url).Contains(url);
        if (model.Preview(url, link) is not { } p) return null;
        var box = new StackPanel { Spacing = 4, Margin = new Thickness(0, 4, 0, 4), MaxWidth = 360 };
        if (p.Encoded is { } bytes)
        {
            var img = new Image { MaxWidth = 360, MaxHeight = 280, Stretch = Stretch.Uniform, HorizontalAlignment = HorizontalAlignment.Left };
            _ = SetImage(img, bytes);
            box.Children.Add(img);
        }
        if (!p.ImageOnly)
        {
            if (p.Site.Length > 0) box.Children.Add(new TextBlock { Text = p.Site, Opacity = 0.6, Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"] });
            if (p.Title.Length > 0) box.Children.Add(new TextBlock { Text = p.Title, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
            if (p.Description.Length > 0) box.Children.Add(new TextBlock { Text = p.Description, TextWrapping = TextWrapping.Wrap, MaxLines = 3, Opacity = 0.8 });
        }
        if (box.Children.Count == 0) return null;
        var card = new Border
        {
            Child = box, Padding = new Thickness(p.ImageOnly ? 0 : 10), CornerRadius = new CornerRadius(6),
            BorderThickness = new Thickness(p.ImageOnly ? 0 : 1),
            BorderBrush = (Brush)Application.Current.Resources["CardStrokeColorDefaultBrush"],
            Background = p.ImageOnly ? null : (Brush)Application.Current.Resources["CardBackgroundFillColorDefaultBrush"],
        };
        card.Tapped += (_, _) => OpenUrl(url);
        var para = new Paragraph();
        para.Inlines.Add(new InlineUIContainer { Child = card });
        return para;
    }

    private static async Task SetImage(Image img, byte[] bytes)
    {
        if (await AppModel.Image(bytes, 720) is { } bmp) img.Source = bmp;
    }

    /// <summary>A run of joins and parts: its summary, or (opened) each of them.</summary>
    private void Fold(Paragraph p, LineItem row)
    {
        var link = new Hyperlink { UnderlineStyle = UnderlineStyle.None };
        link.Inlines.Add(new Run { Text = row.Open ? "\u2296 " + model.T("Fold") : "\u2295 " + row.Summary(model.T) });
        link.Click += (_, _) =>
        {
            if (shown is { } b) model.Toggle(b, row);
        };
        p.Inlines.Add(link);
        if (!row.Open) return;
        foreach (var w in row.AllWords)
        {
            p.Inlines.Add(new LineBreak());
            p.Inlines.Add(new Run { Text = uniffi.balloon_core.BalloonCoreMethods.Strip(w) });
        }
    }

    /// <summary>Words with IRC's formatting (bold, colours...) as runs, links clickable.</summary>
    private void Words(InlineCollection to, string words)
    {
        foreach (var span in uniffi.balloon_core.BalloonCoreMethods.FormatSpans(words))
        {
            var st = span.Style;
            var at = 0;
            foreach (Match m in Url.Matches(span.Text))
            {
                if (m.Index > at) to.Add(Styled(span.Text[at..m.Index], st));
                var url = m.Value.StartsWith("www.", StringComparison.OrdinalIgnoreCase) ? "https://" + m.Value : m.Value;
                if (Uri.TryCreate(url, UriKind.Absolute, out var uri) && uri.Scheme is "http" or "https")
                {
                    var h = new Hyperlink { NavigateUri = uri };
                    h.Inlines.Add(new Run { Text = m.Value });
                    ToolTipService.SetToolTip(h, uri.ToString());
                    to.Add(h);
                }
                else to.Add(Styled(m.Value, st));
                at = m.Index + m.Length;
            }
            if (at < span.Text.Length) to.Add(Styled(span.Text[at..], st));
        }
    }

    private Run Styled(string text, uniffi.balloon_core.Style st)
    {
        var r = new Run { Text = text };
        if (st.Bold) r.FontWeight = Microsoft.UI.Text.FontWeights.Bold;
        if (st.Italic) r.FontStyle = Windows.UI.Text.FontStyle.Italic;
        if (st.Mono) r.FontFamily = new FontFamily("Consolas");
        var deco = Windows.UI.Text.TextDecorations.None;
        if (st.Underline) deco |= Windows.UI.Text.TextDecorations.Underline;
        if (st.Strike) deco |= Windows.UI.Text.TextDecorations.Strikethrough;
        r.TextDecorations = deco;
        var fg = st.Reverse ? st.Bg : st.Fg;
        if (mircColors && fg != null && Hex(fg) is { } c) r.Foreground = new SolidColorBrush(c);
        return r;
    }

    private static Windows.UI.Color? Hex(string s)
    {
        if (s.Length != 7 || s[0] != '#') return null;
        try
        {
            return Microsoft.UI.ColorHelper.FromArgb(255, Convert.ToByte(s[1..3], 16), Convert.ToByte(s[3..5], 16), Convert.ToByte(s[5..7], 16));
        }
        catch (FormatException)
        {
            return null;
        }
    }

    // ------------------------------------------------------------ members

    private void OnMembersToggled(object sender, RoutedEventArgs e)
    {
        model.Set("show_members", System.Text.Json.Nodes.JsonValue.Create(MembersToggle.IsChecked == true));
        ShowMembers();
    }

    private void ShowMembers()
    {
        var item = shown is { } b ? model.Buffers.FirstOrDefault(x => x.Id == b) : null;
        var channel = item is { IsChannel: true };
        MembersToggle.Visibility = channel ? Visibility.Visible : Visibility.Collapsed;
        MembersToggle.IsChecked = model.Bool("show_members");
        var show = channel && model.Bool("show_members");
        MemberPane.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        if (!show || item == null) return;
        var list = model.SortedMembers(item.Id);
        MemberList.ItemsSource = list;
        MemberCount.Text = list.Count == 1 ? model.T("1 person") : model.T("{n} people").Replace("{n}", list.Count.ToString());
    }

    /// <summary>A member clicked: their nick into what the user types.</summary>
    private void OnMemberClick(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is not MemberItem m) return;
        InputBox.Text = InputBox.Text.Length == 0 ? m.Nick + ": " : InputBox.Text.TrimEnd() + " " + m.Nick + " ";
        InputBox.SelectionStart = InputBox.Text.Length;
        InputBox.Focus(FocusState.Programmatic);
    }

    private void OnMemberRightTapped(object sender, RightTappedRoutedEventArgs e)
    {
        if ((e.OriginalSource as FrameworkElement)?.DataContext is not MemberItem m || shown is not { } b) return;
        var f = new MenuFlyout();
        var nick = m.Nick;
        if (!model.IsMatrix(b))
        {
            Item(f.Items, "Open a Conversation", "\uE8BD", () => model.Input(b, "/query " + nick));
            Item(f.Items, "Who Is This?", "\uE946", () => model.Input(b, "/whois " + nick));
        }
        var ignored = model.IsIgnored(b, nick);
        Item(f.Items, ignored ? "Stop Ignoring" : "Ignore", "\uE7BA", () => model.Ignore(b, nick, !ignored));
        if (model.IsOperator(b) && !model.IsMatrix(b))
        {
            f.Items.Add(new MenuFlyoutSeparator());
            var op = m.Member.Prefix.Contains('@');
            Item(f.Items, op ? "Take Operator" : "Make Operator", "\uE7EF", () => model.Input(b, $"/mode {(op ? "-" : "+")}o {nick}"));
            var voice = m.Member.Prefix.Contains('+');
            Item(f.Items, voice ? "Take Voice" : "Give Voice", "\uE720", () => model.Input(b, $"/mode {(voice ? "-" : "+")}v {nick}"));
            Item(f.Items, "Kick", "\uE711", () => model.Input(b, "/kick " + nick));
            Item(f.Items, "Ban", "\uE733", () =>
            {
                model.Input(b, $"/mode +b {nick}!*@*");
                model.Input(b, "/kick " + nick);
            });
        }
        f.ShowAt(MemberList, e.GetPosition(MemberList));
        e.Handled = true;
    }

    private void ShowTyping(string[] nicks)
    {
        TypingText.Text = nicks.Length switch
        {
            0 => "",
            1 => model.T("{nick} is typing…").Replace("{nick}", nicks[0]),
            _ => model.T("{nicks} are typing…").Replace("{nicks}", string.Join(", ", nicks)),
        };
    }

    // ------------------------------------------------------------ notifications

    private void Notify(BufferItem b, uniffi.balloon_core.Line line)
    {
        var mention = line.Highlight && model.Bool("notifications");
        var query = b.IsQuery && model.Bool("notify_queries") && !model.IsMuted(b.Id);
        if (!mention && !query) return;
        var words = uniffi.balloon_core.BalloonCoreMethods.Strip(line.Text);
        var text = line.Kind == uniffi.balloon_core.LineKind.Action ? $"* {line.Nick} {words}" : $"{line.Nick}: {words}";
        Notifier.Show(b.Id, b.Name, text);
    }

    // ------------------------------------------------------------ typing

    /// <summary>Tab completes a nick (Tab again: the next); Up and Down go through what was sent.</summary>
    private void OnInputPreviewKey(object sender, KeyRoutedEventArgs e)
    {
        switch (e.Key)
        {
            case VirtualKey.Tab when shown is { } b:
                e.Handled = true;
                Complete(b);
                break;
            case VirtualKey.Up when sent.Count > 0 && !InputBox.Text.Contains('\n'):
                e.Handled = true;
                historyAt = historyAt < 0 ? sent.Count - 1 : Math.Max(0, historyAt - 1);
                SetInput(sent[historyAt]);
                break;
            case VirtualKey.Down when historyAt >= 0:
                e.Handled = true;
                historyAt++;
                if (historyAt >= sent.Count)
                {
                    historyAt = -1;
                    SetInput("");
                }
                else SetInput(sent[historyAt]);
                break;
        }
    }

    private readonly List<string> sent = new();
    private int historyAt = -1;
    private (string Start, string Prefix, List<string> Nicks, int At)? completing;
    private bool settingInput;

    private void SetInput(string text)
    {
        settingInput = true;
        InputBox.Text = text;
        InputBox.SelectionStart = text.Length;
        settingInput = false;
    }

    private void Complete(ulong buffer)
    {
        if (completing is { } c)
        {
            var at = (c.At + 1) % c.Nicks.Count;
            completing = c with { At = at };
            SetInput(c.Start + c.Nicks[at] + (c.Start.Length == 0 ? ": " : " "));
            return;
        }
        var text = InputBox.Text[..InputBox.SelectionStart];
        var space = text.LastIndexOf(' ');
        var start = text[..(space + 1)];
        var prefix = text[(space + 1)..];
        if (prefix.Length == 0) return;
        var nicks = model.SortedMembers(buffer).Select(m => m.Nick)
            .Where(n => n.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
            .OrderBy(n => n.ToLowerInvariant()).ToList();
        if (nicks.Count == 0) return;
        completing = (start, prefix, nicks, 0);
        SetInput(start + nicks[0] + (start.Length == 0 ? ": " : " "));
    }

    private DateTime typingSince;
    private DispatcherQueueTimer? typingTimer;

    private void OnInputChanged(object sender, TextChangedEventArgs e)
    {
        if (settingInput) return;
        completing = null;
        if (shown is not { } b) return;
        if (InputBox.Text.Length == 0 || InputBox.Text.StartsWith('/'))
        {
            StopTyping();
            return;
        }
        // told at most every few seconds, and stopped after a while of no typing
        if (DateTime.Now - typingSince > TimeSpan.FromSeconds(4))
        {
            typingSince = DateTime.Now;
            model.SetTyping(b, true);
        }
        typingTimer ??= MakeTypingTimer();
        typingTimer.Stop();
        typingTimer.Start();
    }

    private DispatcherQueueTimer MakeTypingTimer()
    {
        var t = DispatcherQueue.CreateTimer();
        t.Interval = TimeSpan.FromSeconds(6);
        t.IsRepeating = false;
        t.Tick += (_, _) => StopTyping();
        return t;
    }

    private void StopTyping()
    {
        typingTimer?.Stop();
        if (typingSince == default || shown is not { } b) return;
        typingSince = default;
        model.SetTyping(b, false);
    }

    // ------------------------------------------------------------ files

    private async void OnAttach(object sender, RoutedEventArgs e)
    {
        try
        {
            var picker = new Windows.Storage.Pickers.FileOpenPicker();
            WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(this));
            picker.FileTypeFilter.Add("*");
            if (await picker.PickSingleFileAsync() is { } file) await Offer(file);
        }
        catch (Exception x)
        {
            App.Log(x);
        }
    }

    /// <summary>A picture pasted (a file copied, or an image): offered to send; text pastes as text.</summary>
    private async void OnPaste(object sender, TextControlPasteEventArgs e)
    {
        try
        {
            var data = Windows.ApplicationModel.DataTransfer.Clipboard.GetContent();
            if (data.Contains(Windows.ApplicationModel.DataTransfer.StandardDataFormats.StorageItems))
            {
                e.Handled = true;
                foreach (var it in await data.GetStorageItemsAsync())
                    if (it is Windows.Storage.StorageFile f) { await Offer(f); break; }
            }
            else if (data.Contains(Windows.ApplicationModel.DataTransfer.StandardDataFormats.Bitmap)
                     && !data.Contains(Windows.ApplicationModel.DataTransfer.StandardDataFormats.Text))
            {
                e.Handled = true;
                var r = await data.GetBitmapAsync();
                using var stream = await r.OpenReadAsync();
                var png = await ToPng(stream);
                await Offer(new Picked($"picture-{DateTime.Now:yyyyMMdd-HHmmss}.png", "image/png", png));
            }
        }
        catch (Exception x)
        {
            App.Log(x);
        }
    }

    private static async Task<byte[]> ToPng(Windows.Storage.Streams.IRandomAccessStream stream)
    {
        var dec = await Windows.Graphics.Imaging.BitmapDecoder.CreateAsync(stream);
        var bmp = await dec.GetSoftwareBitmapAsync();
        using var outStream = new Windows.Storage.Streams.InMemoryRandomAccessStream();
        var enc = await Windows.Graphics.Imaging.BitmapEncoder.CreateAsync(Windows.Graphics.Imaging.BitmapEncoder.PngEncoderId, outStream);
        enc.SetSoftwareBitmap(bmp);
        await enc.FlushAsync();
        var bytes = new byte[outStream.Size];
        outStream.Seek(0);
        await outStream.ReadAsync(bytes.AsBuffer(), (uint)bytes.Length, Windows.Storage.Streams.InputStreamOptions.None);
        return bytes;
    }

    private void OnDragOver(object sender, DragEventArgs e)
    {
        if (shown is { } b && model.Buffers.FirstOrDefault(x => x.Id == b) is { IsServer: false }
            && e.DataView.Contains(Windows.ApplicationModel.DataTransfer.StandardDataFormats.StorageItems))
        {
            e.AcceptedOperation = Windows.ApplicationModel.DataTransfer.DataPackageOperation.Copy;
            e.DragUIOverride.Caption = model.T("Send");
        }
    }

    private async void OnDrop(object sender, DragEventArgs e)
    {
        try
        {
            if (!e.DataView.Contains(Windows.ApplicationModel.DataTransfer.StandardDataFormats.StorageItems)) return;
            foreach (var it in await e.DataView.GetStorageItemsAsync())
                if (it is Windows.Storage.StorageFile f) { await Offer(f); break; }
        }
        catch (Exception x)
        {
            App.Log(x);
        }
    }

    private async Task Offer(Windows.Storage.StorageFile file)
    {
        var buf = await Windows.Storage.FileIO.ReadBufferAsync(file);
        var bytes = new byte[buf.Length];
        using (var r = Windows.Storage.Streams.DataReader.FromBuffer(buf)) r.ReadBytes(bytes);
        var mime = string.IsNullOrEmpty(file.ContentType) ? AppModel.MimeOf(file.Name) : file.ContentType;
        await Offer(new Picked(file.Name, mime, bytes));
    }

    /// <summary>A file to send: where it goes said first, and a photo's location taken out if
    /// the user wants (on by default).</summary>
    private async Task Offer(Picked file)
    {
        if (shown is not { } buffer) return;
        var dest = model.UploadDestination(buffer);
        var box = new StackPanel { Spacing = 12, MaxWidth = 420 };
        if (file.Mime.StartsWith("image/") && await AppModel.Image(file.Data, 640) is { } img)
            box.Children.Add(new Image { Source = img, MaxHeight = 220, Stretch = Stretch.Uniform });
        var size = file.Data.Length < 1024 * 1024 ? $"{file.Data.Length / 1024.0:0} kB" : $"{file.Data.Length / 1048576.0:0.0} MB";
        var words = dest.Room && dest.Encrypted
            ? model.T("{size}. It is sent to the room through your Matrix server, encrypted: only the people in the room can open it.")
            : dest.Room
                ? model.T("{size}. It is sent to the room through your Matrix server. The room is not encrypted: the server and the people in the room can open it.")
                : model.T("{size}. It is uploaded to {dest}; anyone with the link can open it. The link is put in your message line, so you can add text before you send it.");
        box.Children.Add(new TextBlock { Text = words.Replace("{size}", size).Replace("{dest}", dest.Words), TextWrapping = TextWrapping.Wrap });
        var hasLocation = uniffi.balloon_core.BalloonCoreMethods.HasLocation(file.Data);
        var strip = new CheckBox { Content = model.T("Remove the location where the photo was taken"), IsChecked = true };
        if (hasLocation) box.Children.Add(strip);
        var d = new ContentDialog
        {
            XamlRoot = Content.XamlRoot, Title = model.T("Send {name}?").Replace("{name}", file.Name), Content = box,
            PrimaryButtonText = model.T(dest.Room ? "Send" : "Upload"), CloseButtonText = model.T("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        if (await d.ShowAsync() != ContentDialogResult.Primary) return;
        if (hasLocation && strip.IsChecked == true)
            file = file with { Data = uniffi.balloon_core.BalloonCoreMethods.WithoutLocation(file.Data) };
        model.Send(file, buffer, url =>
        {
            // the link into the line the user types, to send with words of their own
            if (shown != buffer) return;
            var t = InputBox.Text.TrimEnd();
            SetInput(t.Length == 0 ? url : t + " " + url);
            InputBox.Focus(FocusState.Programmatic);
        });
    }

    // ------------------------------------------------------------ window and keys

    /// <summary>The window's size kept for next time (not while maximized: the size before).</summary>
    private void KeepGeometry()
    {
        var max = AppWindow.Presenter is Microsoft.UI.Windowing.OverlappedPresenter { State: Microsoft.UI.Windowing.OverlappedPresenterState.Maximized };
        var old = model.Get("window") as System.Text.Json.Nodes.JsonObject;
        var geo = new System.Text.Json.Nodes.JsonObject
        {
            ["width"] = max && old?["width"] != null ? old["width"]!.DeepClone() : AppWindow.Size.Width,
            ["height"] = max && old?["height"] != null ? old["height"]!.DeepClone() : AppWindow.Size.Height,
            ["maximized"] = max,
        };
        model.Set("window", geo);
    }

    private int ComicCols = 1;

    private static bool Down(Windows.System.VirtualKey k) =>
        Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(k).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down);

    /// <summary>The shortcuts of the other apps: views, channels, sizes.</summary>
    private void OnShortcut(object sender, KeyRoutedEventArgs e)
    {
        var ctrl = Down(Windows.System.VirtualKey.Control);
        var alt = Down(Windows.System.VirtualKey.Menu);
        var shift = Down(Windows.System.VirtualKey.Shift);
        var k = e.Key;
        bool done = true;
        if (ctrl && !alt && k == Windows.System.VirtualKey.E && shown != null && !IsServerShown())
        {
            ComicToggle.IsChecked = ComicToggle.IsChecked != true;
            OnViewToggled(ComicToggle, new RoutedEventArgs());
        }
        else if (ctrl && !alt && k == Windows.System.VirtualKey.P && MembersToggle.Visibility == Visibility.Visible)
        {
            MembersToggle.IsChecked = MembersToggle.IsChecked != true;
            OnMembersToggled(MembersToggle, new RoutedEventArgs());
        }
        else if ((ctrl && k == Windows.System.VirtualKey.PageDown) || (alt && k == Windows.System.VirtualKey.Down)) Step(1);
        else if ((ctrl && k == Windows.System.VirtualKey.PageUp) || (alt && k == Windows.System.VirtualKey.Up)) Step(-1);
        else if (alt && !ctrl && k >= Windows.System.VirtualKey.Number1 && k <= Windows.System.VirtualKey.Number9) Pick(k - Windows.System.VirtualKey.Number1);
        else if ((ctrl && !shift && k == Windows.System.VirtualKey.J) || (alt && k == Windows.System.VirtualKey.A)) NextUnread();
        else if (ctrl && k == Windows.System.VirtualKey.W && shown is { } b && !IsServerShown()) model.Close(b);
        else if (ctrl && k == Windows.System.VirtualKey.L) InputBox.Focus(FocusState.Keyboard);
        else if (ctrl && k == Windows.System.VirtualKey.K && shown is { } on && model.Buffers.FirstOrDefault(x => x.Id == on) is { } cur) _ = JoinChannel(cur);
        else if (ctrl && k == (Windows.System.VirtualKey)188) OpenSettings(null); // Ctrl+,
        else if (ctrl && k is (Windows.System.VirtualKey)187 or Windows.System.VirtualKey.Add) TextSize(1);
        else if (ctrl && k is (Windows.System.VirtualKey)189 or Windows.System.VirtualKey.Subtract) TextSize(-1);
        else if (ctrl && k is Windows.System.VirtualKey.Number0 or Windows.System.VirtualKey.NumberPad0) TextSize(0);
        else if (ctrl && k == Windows.System.VirtualKey.Q) Close();
        else done = false;
        e.Handled = done;
    }

    private bool IsServerShown() => shown is { } b && model.Buffers.FirstOrDefault(x => x.Id == b) is { IsServer: true };

    /// <summary>The next or the one before in the channel list.</summary>
    private void Step(int by)
    {
        var n = model.Buffers.Count;
        if (n == 0) return;
        var i = BufferList.SelectedIndex;
        BufferList.SelectedIndex = ((i < 0 ? 0 : i + by) % n + n) % n;
        BufferList.ScrollIntoView(BufferList.SelectedItem);
    }

    /// <summary>The nth channel (not counting the networks), as Alt+1 to 9.</summary>
    private void Pick(int n)
    {
        var item = model.Buffers.Where(b => !b.IsServer).Skip(n).FirstOrDefault();
        if (item != null) { BufferList.SelectedItem = item; BufferList.ScrollIntoView(item); }
    }

    /// <summary>The next channel with something unread: mentions first.</summary>
    private void NextUnread()
    {
        var all = model.Buffers.ToList();
        var at = Math.Max(0, BufferList.SelectedIndex);
        var order = Enumerable.Range(1, all.Count).Select(d => all[(at + d) % all.Count]).Where(b => b.HasBadge).ToList();
        var item = order.FirstOrDefault(b => b.Mentioned) ?? order.FirstOrDefault();
        if (item != null) { BufferList.SelectedItem = item; BufferList.ScrollIntoView(item); }
    }

    /// <summary>The letters bigger or smaller (in the text), or the comic's panels (fewer or more to a row).</summary>
    private void TextSize(int by)
    {
        if (ComicGrid.Visibility == Visibility.Visible)
        {
            var per = (int)model.Num("comic_panels_per_row");
            var now = per > 0 ? per : Math.Max(1, ComicCols);
            var next = by == 0 ? 0 : Math.Clamp(now - by, 1, 4);
            model.Set("comic_panels_per_row", next);
            return;
        }
        var size = model.Num("win_text_size");
        var cur = size > 0 ? size : 14;
        model.Set("win_text_size", by == 0 ? 0 : Math.Clamp(cur + by, 9, 28));
    }
}
