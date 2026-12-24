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

/// <summary>
/// A row of the text view: a line, or (joins and parts shown compact) a run of joins, parts,
/// quits and nick changes in one row that opens when clicked.
/// </summary>
public sealed class LineItem
{
    internal LineItem(ulong buffer, Line line, string words)
    {
        Buffer = buffer;
        Lines = new List<Line> { line };
        this.words = new List<string> { words };
    }

    private LineItem(ulong buffer, List<Line> lines, List<string> words, bool open)
    {
        Buffer = buffer;
        Lines = lines;
        this.words = words;
        Open = open;
    }

    internal List<Line> Lines { get; }
    private readonly List<string> words;
    internal Line Line => Lines[^1];
    public ulong Id => Line.Id;
    internal bool Open { get; }

    /// <summary>A run of more than one join, part and the like.</summary>
    internal bool IsFold => Lines.Count > 1;

    /// <summary>Whether a line folds into a run (compact): joins, parts, quits, nick changes of others.</summary>
    internal static bool Folds(Line l) => l.Kind is LineKind.Join or LineKind.Part or LineKind.Quit or LineKind.Nick && !l.Own;

    internal LineItem With(Line line, string w) =>
        new(Buffer, Lines.Append(line).ToList(), words.Append(w).ToList(), Open);

    internal LineItem Toggled() => new(Buffer, Lines, words, !Open);

    internal LineItem Copy() => new(Buffer, Lines, words, Open);

    /// <summary>The pictures and pages the row shows under its words.</summary>
    internal List<string> Previews(bool images, bool links)
    {
        var l = Line;
        if (IsFold || l.Deleted) return new();
        if (AppModel.ShowsMedia(l)) return new() { AppModel.MediaUrl(Buffer, l.Msgid) };
        if (l.Kind is not (LineKind.Privmsg or LineKind.Action or LineKind.Notice)) return new();
        var imgs = images ? AppModel.ImageLinks(l.Text) : new();
        var pages = links ? AppModel.Links(l.Text).Where(u => !imgs.Contains(u)).Take(1).ToList() : new();
        return imgs.Concat(pages).ToList();
    }

    internal bool Shows(string url) =>
        url.StartsWith(AppModel.MediaPrefix) ? AppModel.ShowsMedia(Line) && url == AppModel.MediaUrl(Buffer, Line.Msgid)
            : Line.Text.Contains(url);

    /// <summary>The buffer the row is in (for a Matrix picture's address).</summary>
    internal ulong Buffer { get; }

    internal LineItem Replaced(Line line, string w)
    {
        var i = Lines.FindIndex(x => x.Id == line.Id);
        if (i < 0) return this;
        var l = Lines.ToList();
        var ws = words.ToList();
        l[i] = line;
        ws[i] = w;
        return new LineItem(Buffer, l, ws, Open);
    }

    /// <summary>The words of the row: IRC's formatting codes still in them (for the spans).</summary>
    internal string Words => Line.Kind == LineKind.Action ? $"* {Line.Nick} {words[^1]}" : words[^1];

    internal IEnumerable<string> AllWords => words;

    public string Time(bool seconds = false) =>
        DateTimeOffset.FromUnixTimeMilliseconds((long)(Lines[0].Time * 1000)).ToLocalTime().ToString(seconds ? "HH:mm:ss" : "HH:mm");

    internal bool IsMessage => Line.Kind is LineKind.Privmsg or LineKind.Notice;
    internal string Nick => IsMessage ? Line.Nick : "";
    internal bool Highlight => Line.Highlight && !Line.Own;
    /// <summary>Joins, parts and the like: quieter than what people say.</summary>
    internal double Opacity => IsMessage || Line.Kind == LineKind.Action ? 1.0 : 0.6;

    /// <summary>What a fold says: who came, went and changed names (as the other apps).</summary>
    internal string Summary(Func<string, string> t)
    {
        static string Names(List<string> nicks, Func<string, string> t)
        {
            var seen = nicks.Distinct().ToList();
            if (seen.Count <= 4) return string.Join(", ", seen);
            return t("{names} and {n} more").Replace("{names}", string.Join(", ", seen.Take(3))).Replace("{n}", (seen.Count - 3).ToString());
        }
        var parts = new List<string>();
        foreach (var (kind, one, many) in new[]
                 {
                     (LineKind.Join, "{n} joined", "{names} joined"), (LineKind.Part, "{n} left", "{names} left"),
                     (LineKind.Quit, "{n} quit", "{names} quit"),
                 })
        {
            var who = Lines.Where(l => l.Kind == kind).Select(l => l.Nick).ToList();
            if (who.Distinct().Count() == 1) parts.Add(t(one).Replace("{n}", who[0]));
            else if (who.Count > 0) parts.Add(t(many).Replace("{names}", Names(who, t)));
        }
        var nicks = Lines.Where(l => l.Kind == LineKind.Nick).ToList();
        foreach (var l in nicks.Take(3))
            parts.Add(t("{o} is now known as {n}").Replace("{o}", l.Nick).Replace("{n}", l.Args.FirstOrDefault() ?? ""));
        if (nicks.Count > 3) parts.Add(t("{n} more nick changes").Replace("{n}", (nicks.Count - 3).ToString()));
        return string.Join(" \u00b7 ", parts);
    }

    private static readonly Windows.UI.Color[] Colors =
    {
        ColorHelper.FromArgb(255, 0xC0, 0x39, 0x2B), ColorHelper.FromArgb(255, 0x27, 0x6F, 0xBF),
        ColorHelper.FromArgb(255, 0x1E, 0x8C, 0x45), ColorHelper.FromArgb(255, 0x8E, 0x44, 0xAD),
        ColorHelper.FromArgb(255, 0xD3, 0x54, 0x00), ColorHelper.FromArgb(255, 0x16, 0xA0, 0x85),
        ColorHelper.FromArgb(255, 0xB0, 0x3A, 0x8A), ColorHelper.FromArgb(255, 0x7F, 0x8C, 0x0D),
    };

    /// <summary>A colour of its own for each nick, the same every time.</summary>
    internal static Windows.UI.Color NickColor(string nick)
    {
        uint h = 2166136261;
        foreach (var c in nick.ToLowerInvariant()) h = (h ^ c) * 16777619;
        return Colors[h % (uint)Colors.Length];
    }
}

/// <summary>Someone in a channel, as the member list shows them.</summary>
public sealed class MemberItem
{
    internal MemberItem(Member m) => Member = m;

    internal Member Member { get; }
    public string Nick => Member.Nick;
    /// <summary>The highest of their modes (@, +...), if any.</summary>
    public string Prefix => Member.Prefix.Length > 0 ? Member.Prefix[..1] : "";
    /// <summary>Away: dimmed.</summary>
    public double Dim => Member.Away ? 0.5 : 1.0;
}
