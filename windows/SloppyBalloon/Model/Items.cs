using System.ComponentModel;
using System.Runtime.CompilerServices;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;
using uniffi.balloon_core;

namespace SloppyBalloon.Model;

/// <summary>Something the views show that can change: tells them when it does.</summary>
public abstract class Observable : INotifyPropertyChanged
{
    public event PropertyChangedEventHandler? PropertyChanged;

    protected void Set<T>(ref T field, T value, [CallerMemberName] string? name = null)
    {
        if (EqualityComparer<T>.Default.Equals(field, value)) return;
        field = value;
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
    }

    protected void Changed(string name) => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}

/// <summary>A row in the channel list: a network's heading, or one of its buffers.</summary>
public sealed class BufferItem : Observable
{
    internal BufferItem(BufferInfo info)
    {
        this.info = info;
        unread = info.Unread;
        highlights = info.Highlights;
    }

    internal BufferInfo info;
    private uint unread, highlights;
    private bool muted, connected = true;

    public ulong Id => info.Id;
    public ulong Network => info.Network;
    internal BufferKind Kind => info.Kind;

    public string Name => string.IsNullOrEmpty(info.Title) ? info.Name : info.Title;
    /// <summary>The topic, without IRC's formatting codes.</summary>
    public string Topic => BalloonCoreMethods.Strip(info.Topic);
    public bool IsServer => info.Kind == BufferKind.Server;
    public bool IsChannel => info.Kind == BufferKind.Channel;
    public bool IsQuery => info.Kind == BufferKind.Query;
    public string Glyph => info.Kind switch
    {
        BufferKind.Server => "\uE968",  // network
        BufferKind.Query => "\uE77B",   // person
        _ => info.Encrypted ? "\uE72E" : "\uE8F2", // lock, conversation
    };

    public int Unread => (int)unread;
    public bool HasBadge => unread > 0 && (!muted || highlights > 0);
    /// <summary>Someone mentioned the user: the badge stands out.</summary>
    public bool Mentioned => highlights > 0;
    public Thickness Indent => new(IsServer ? 0 : 16, 0, 0, 0);
    /// <summary>Unread talk: the name in bold.</summary>
    public Windows.UI.Text.FontWeight Weight =>
        unread > 0 && !muted ? Microsoft.UI.Text.FontWeights.SemiBold : Microsoft.UI.Text.FontWeights.Normal;
    /// <summary>A channel the user is not in (any more), or a network not connected: dimmed.</summary>
    public double Dim => (IsChannel && !info.Joined) || (IsServer && !connected) ? 0.5 : 1.0;

    internal bool Muted
    {
        get => muted;
        set { muted = value; Refresh(); }
    }

    internal bool Connected
    {
        get => connected;
        set { connected = value; Changed(nameof(Dim)); }
    }

    internal void Update(BufferInfo b)
    {
        info = b;
        foreach (var n in new[] { nameof(Name), nameof(Topic), nameof(Glyph), nameof(Dim) })
            Changed(n);
    }

    /// <summary>A line someone said came in while the buffer was not shown.</summary>
    internal void Heard(bool highlight)
    {
        unread++;
        if (highlight) highlights++;
        Refresh();
    }

    internal void MarkRead()
    {
        unread = highlights = 0;
        Refresh();
    }

    private void Refresh()
    {
        foreach (var n in new[] { nameof(Unread), nameof(HasBadge), nameof(Mentioned), nameof(Weight) })
            Changed(n);
    }
}

/// <summary>A line of a buffer, as the text view shows it.</summary>
public sealed class LineItem
{
    internal LineItem(Line line, string words)
    {
        Line = line;
        // an action: "* nick does something", as on IRC
        // without IRC's formatting codes for now (they come later, as formatting)
        words = BalloonCoreMethods.Strip(words);
        Words = line.Kind == LineKind.Action ? $"* {line.Nick} {words}" : words;
    }

    internal Line Line { get; }
    public ulong Id => Line.Id;
    public string Words { get; }
    public string Time => DateTimeOffset.FromUnixTimeMilliseconds((long)(Line.Time * 1000)).ToLocalTime().ToString("HH:mm");
    public bool IsMessage => Line.Kind is LineKind.Privmsg or LineKind.Notice;
    public string Nick => IsMessage ? Line.Nick : "";
    public bool IsEvent => !IsMessage;
    public bool Highlight => Line.Highlight;
    /// <summary>After the nick, before the words.</summary>
    public string Gap => IsMessage ? "  " : "";
    /// <summary>Joins, parts and the like: quieter than what people say.</summary>
    public double Opacity => IsMessage || Line.Kind == LineKind.Action ? 1.0 : 0.6;

    private static readonly Windows.UI.Color[] Colors =
    {
        ColorHelper.FromArgb(255, 0xC0, 0x39, 0x2B), ColorHelper.FromArgb(255, 0x27, 0x6F, 0xBF),
        ColorHelper.FromArgb(255, 0x1E, 0x8C, 0x45), ColorHelper.FromArgb(255, 0x8E, 0x44, 0xAD),
        ColorHelper.FromArgb(255, 0xD3, 0x54, 0x00), ColorHelper.FromArgb(255, 0x16, 0xA0, 0x85),
        ColorHelper.FromArgb(255, 0xB0, 0x3A, 0x8A), ColorHelper.FromArgb(255, 0x7F, 0x8C, 0x0D),
    };

    /// <summary>A colour of its own for each nick, the same every time.</summary>
    public Brush NickBrush
    {
        get
        {
            uint h = 2166136261;
            foreach (var c in Line.Nick.ToLowerInvariant()) h = (h ^ c) * 16777619;
            return new SolidColorBrush(Colors[h % (uint)Colors.Length]);
        }
    }
}
