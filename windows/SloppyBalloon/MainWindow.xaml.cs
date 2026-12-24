using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media.Imaging;
using System.Runtime.InteropServices.WindowsRuntime;
using SloppyBalloon.Model;
using Windows.System;

namespace SloppyBalloon;

public sealed partial class MainWindow : Window
{
    private readonly AppModel model;
    private ulong? shown;

    public MainWindow()
    {
        InitializeComponent();
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(TitleBar);
        // a good size, in the middle of the screen's work area (not under the taskbar)
        var area = Microsoft.UI.Windowing.DisplayArea.GetFromWindowId(AppWindow.Id,
            Microsoft.UI.Windowing.DisplayAreaFallback.Primary).WorkArea;
        var (w, h) = (Math.Min(1100, area.Width - 40), Math.Min(760, area.Height - 40));
        AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(
            area.X + (area.Width - w) / 2, area.Y + (area.Height - h) / 2, w, h));

        model = new AppModel(DispatcherQueue);
        ApplyTheme();
        model.SettingChanged += OnSetting;
        model.MatrixNews += OnMatrixNews;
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
        ComicGrid.ItemsSource = comic.Panels;
        if (comic.Panels.Count > 0) ComicGrid.ScrollIntoView(comic.Panels[^1]);
        InputBox.IsEnabled = SendButton.IsEnabled = true;
        InputBox.PlaceholderText = item == null ? "" : model.T("Message") + " " + item.Name;
        model.Opened(buffer);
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
        if (sv == null || sv.VerticalOffset >= sv.ScrollableHeight - side)
            ComicGrid.ScrollIntoView(shownComic.Panels[^1]);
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
    }

    private void OnComicResized(object sender, SizeChangedEventArgs e)
    {
        Resize(e.NewSize.Width, false);
    }

    private void Resize(double viewWidth, bool always)
    {
        const double gap = 8, padding = 32, wanted = 340;
        var width = viewWidth - padding - 20; // the scroll bar
        var per = (int)model.Num("comic_panels_per_row");
        var cols = per > 0 ? per : Math.Max(1, (int)(width / wanted));
        var s = Math.Floor(width / cols - gap);
        if (Math.Abs(s - side) < 1 && !always) return;
        side = Math.Max(120, s);
        if (ComicGrid.ItemsPanelRoot is ItemsWrapGrid g)
        {
            g.ItemWidth = side + gap;
            g.ItemHeight = side + gap;
        }
        // drawn again at the new size
        if (ComicGrid.ItemsSource is System.Collections.IList items && items.Count > 0)
        {
            var last = items[items.Count - 1];
            ComicGrid.ItemsSource = null;
            ComicGrid.ItemsSource = items;
            ComicGrid.ScrollIntoView(last);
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
            var d = await Task.Run(() => renderer.Panel(p.Panel, px, px, null, false));
            // still the same panel in that place (containers are reused while scrolling)
            if (d == null || args.ItemContainer.Content != p) return;
            var bmp = new WriteableBitmap((int)d.Width, (int)d.Height);
            using (var stream = bmp.PixelBuffer.AsStream()) stream.Write(d.Bgra, 0, d.Bgra.Length);
            bmp.Invalidate();
            img.Source = bmp;
        }
        catch (Exception x)
        {
            App.Log(x);
        }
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
        model.Input(b, InputBox.Text);
        InputBox.Text = "";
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
                or "show_timestamps" or "show_motd":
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
        var matrix = model.IsMatrix(on.Id);
        if (await Ask("Join a Channel", matrix ? "Room address" : "Channel", "", matrix ? "#room:example.org" : "#channel") is { } c)
            model.Join(on.Id, c);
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
}
