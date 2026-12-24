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
        // the first buffer that comes, until the user picks one
        model.Buffers.CollectionChanged += (_, _) =>
        {
            if (BufferList.SelectedItem == null && model.Buffers.FirstOrDefault(x => !x.IsServer) is { } first)
                BufferList.SelectedItem = first;
        };
        model.Status += (account, text, error) =>
        {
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

    private void OnBufferSelected(object sender, SelectionChangedEventArgs e)
    {
        if (BufferList.SelectedItem is BufferItem b) Show(b.Id);
    }

    private void Show(ulong buffer)
    {
        shown = buffer;
        var item = model.Buffers.FirstOrDefault(x => x.Id == buffer);
        BufferTitle.Text = item?.Name ?? "";
        BufferTopic.Text = item?.Topic ?? "";
        BufferTopic.Visibility = string.IsNullOrEmpty(item?.Topic) ? Visibility.Collapsed : Visibility.Visible;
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

    private void OnViewToggled(object sender, RoutedEventArgs e) => ShowView();

    private void ShowView()
    {
        var comic = ComicToggle.IsChecked == true;
        ComicGrid.Visibility = comic ? Visibility.Visible : Visibility.Collapsed;
        LineList.Visibility = comic ? Visibility.Collapsed : Visibility.Visible;
    }

    private void OnComicResized(object sender, SizeChangedEventArgs e)
    {
        const double gap = 8, padding = 32, wanted = 340;
        var width = e.NewSize.Width - padding - 20; // the scroll bar
        var cols = Math.Max(1, (int)(width / wanted));
        var s = Math.Floor(width / cols - gap);
        if (Math.Abs(s - side) < 1) return;
        side = s;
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
        var dark = ((FrameworkElement)Content).ActualTheme == ElementTheme.Dark;
        try
        {
            var renderer = model.Renderer(dark);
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
            var d = new AddNetworkDialog(model) { XamlRoot = Content.XamlRoot };
            if (await d.ShowAsync() == ContentDialogResult.Primary && d.Result is JsonObject cfg)
                model.AddNetwork(cfg);
        }
        catch (Exception x)
        {
            // an async void that throws takes the app down: kept in the log instead
            App.Log(x);
        }
    }
}
