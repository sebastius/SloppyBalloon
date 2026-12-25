using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using SloppyBalloon.Model;
using uniffi.balloon_core;

namespace SloppyBalloon;

/// <summary>
/// Join a channel, as the other apps have it: the network's channel list (IRC) or its public
/// rooms (Matrix), searched as you type; Enter joins what you typed.
/// </summary>
internal sealed class JoinDialog
{
    private sealed record Found(string Address, string Name, string Topic, ulong Users);

    private readonly AppModel model;
    private readonly BufferItem server;
    private readonly bool matrix;
    private readonly ContentDialog dialog;
    private readonly TextBox search = new();
    private readonly ListView list = new() { SelectionMode = ListViewSelectionMode.None, IsItemClickEnabled = true, Height = 380 };
    private readonly TextBlock status = new() { Opacity = 0.7, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(4, 8, 4, 0) };
    private List<Found>? all;
    private DispatcherTimer? typing;
    private string? joined;

    private JoinDialog(AppModel model, BufferItem server, XamlRoot root)
    {
        this.model = model;
        this.server = server;
        matrix = model.IsMatrix(server.Id);
        search.PlaceholderText = model.T(matrix ? "Search rooms, or type a room address" : "Search, or type a channel on {net}")
            .Replace("{net}", server.Name);
        search.TextChanged += (_, _) => Changed();
        search.KeyDown += (_, e) =>
        {
            if (e.Key != Windows.System.VirtualKey.Enter) return;
            e.Handled = true;
            Join(search.Text);
        };
        list.ItemClick += (_, e) => { if (e.ClickedItem is FrameworkElement { Tag: Found f }) Join(f.Address); };
        var body = new StackPanel { Spacing = 8, Width = 480 };
        body.Children.Add(search);
        body.Children.Add(status);
        body.Children.Add(list);
        dialog = new ContentDialog
        {
            XamlRoot = root, Title = model.T(matrix ? "Join a Room" : "Join a Channel"), Content = body,
            PrimaryButtonText = model.T("Join"), CloseButtonText = model.T("Cancel"), DefaultButton = ContentDialogButton.Primary,
        };
        dialog.PrimaryButtonClick += (_, e) =>
        {
            if (search.Text.Trim().Length == 0) e.Cancel = true;
            else Join(search.Text, close: false);
        };
    }

    public static async Task Show(AppModel model, BufferItem server, XamlRoot root)
    {
        var d = new JoinDialog(model, server, root);
        model.ChannelsCame += d.OnChannels;
        model.MatrixNews += d.OnMatrix;
        try
        {
            d.Start();
            await d.dialog.ShowAsync();
        }
        finally
        {
            model.ChannelsCame -= d.OnChannels;
            model.MatrixNews -= d.OnMatrix;
            d.typing?.Stop();
        }
    }

    private void Start()
    {
        if (matrix)
        {
            Say(model.T("Looking for rooms…"));
            model.FindRooms(server.Id, "");
        }
        else if (model.RequestChannels(server.Id))
            Say(model.T("Getting the channel list…"));
        else
            Say(model.T("Type the channel to join."));
    }

    private void Say(string text)
    {
        status.Text = text;
        status.Visibility = text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnChannels(ulong network, ChannelInfo[] channels)
    {
        if (network != server.Network) return;
        all = channels.Select(c => new Found(c.Name, c.Name, c.Topic, c.Users)).ToList();
        Fill();
    }

    private void OnMatrix(string id, MatrixEvent e)
    {
        if (e is not MatrixEvent.RoomsFound r || model.ConfigIdOf(server.Id) != id) return;
        if (r.Search != search.Text.Trim()) return; // an older search
        if (r.Error.Length > 0)
        {
            all = new();
            list.Items.Clear();
            Say(r.Error);
            return;
        }
        all = r.Rooms.Select(x => new Found(x.Address, x.Name.Length > 0 ? x.Name : x.Address, x.Topic, x.Members)).ToList();
        Fill();
    }

    private void Changed()
    {
        if (!matrix)
        {
            Fill();
            return;
        }
        // the server searches: asked once the typing stops
        typing ??= new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(400) };
        typing.Stop();
        typing.Tick -= Search;
        typing.Tick += Search;
        typing.Start();
    }

    private void Search(object? sender, object e)
    {
        typing?.Stop();
        Say(model.T("Looking for rooms…"));
        model.FindRooms(server.Id, search.Text.Trim());
    }

    private void Fill()
    {
        if (all == null) return;
        list.Items.Clear();
        var q = search.Text.Trim().TrimStart('#').ToLowerInvariant();
        var hits = matrix ? all : all.Where(c => q.Length == 0 || c.Name.ToLowerInvariant().Contains(q) || c.Topic.ToLowerInvariant().Contains(q)).ToList();
        foreach (var f in hits.Take(200)) list.Items.Add(Row(f));
        Say(hits.Count == 0
            ? model.T(matrix ? "No rooms found. Press Enter to join the address you typed." : "No channels found. Press Enter to join the channel you typed.")
            : hits.Count > 200 ? model.T("The first 200; type to find others.") : "");
    }

    private FrameworkElement Row(Found f)
    {
        var g = new Grid { Tag = f, Padding = new Thickness(0, 6, 0, 6), ColumnSpacing = 12 };
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var words = new StackPanel();
        words.Children.Add(new TextBlock { Text = f.Name, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, TextTrimming = TextTrimming.CharacterEllipsis });
        if (matrix && f.Name != f.Address)
            words.Children.Add(new TextBlock { Text = f.Address, Opacity = 0.6, FontSize = 12, TextTrimming = TextTrimming.CharacterEllipsis });
        var topic = uniffi.balloon_core.BalloonCoreMethods.Strip(f.Topic);
        if (topic.Length > 0)
            words.Children.Add(new TextBlock { Text = topic, Opacity = 0.8, FontSize = 12, TextWrapping = TextWrapping.Wrap, MaxLines = 2, TextTrimming = TextTrimming.CharacterEllipsis });
        g.Children.Add(words);
        var count = new TextBlock { Text = f.Users.ToString(), Opacity = 0.6, VerticalAlignment = VerticalAlignment.Center };
        Grid.SetColumn(count, 1);
        g.Children.Add(count);
        ToolTipService.SetToolTip(count, model.T("People"));
        return g;
    }

    private void Join(string what, bool close = true)
    {
        what = what.Trim();
        if (what.Length == 0 || joined != null) return;
        joined = what;
        model.Join(server.Id, what);
        if (close) dialog.Hide();
    }
}
