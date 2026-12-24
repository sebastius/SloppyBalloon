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
        var (w, h) = (Math.Min(1100, area.Width - 40), Math.Min(760, area.Height - 40));
        AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(
            area.X + (area.Width - w) / 2, area.Y + (area.Height - h) / 2, w, h));

        model = new AppModel(DispatcherQueue);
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
        if (ComicGrid.ItemsPanelRoot is ItemsWrapGrid g && Math.Abs(g.ItemWidth - (side + 8)) > 0.5)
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
        }
        catch (Exception x)
        {
            App.Log(x);
        }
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
        MemberCount.Text = model.T("{n} people").Replace("{n}", list.Count.ToString());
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
}
