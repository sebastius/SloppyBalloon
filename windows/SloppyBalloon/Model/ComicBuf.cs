using System.Collections.ObjectModel;
using System.Text.RegularExpressions;
using uniffi.balloon_core;

namespace SloppyBalloon.Model;

/// <summary>
/// A buffer's comic: the core's engine turns its lines into panels (as the Linux and Apple
/// apps feed it), and the views draw them with the core's renderer.
/// </summary>
internal sealed partial class ComicBuf
{
    private readonly AppModel model;
    private readonly Comic comic;
    private readonly Heard heard;
    public ulong Buffer { get; }
    public ulong Network { get; }

    /// <summary>The panels, oldest first.</summary>
    public ObservableCollection<PanelItem> Panels { get; } = new();

    public ComicBuf(AppModel model, Session session, ulong buffer, ulong network)
    {
        this.model = model;
        Buffer = buffer;
        Network = network;
        heard = new Heard(session, buffer);
        comic = new Comic(model.Cast, model.Art, model.ComicFont, model.ComicSize, model.Bool("extra_rules"), heard);
        model.Cast.AddSelfNick(model.MyNick(network));
    }

    /// <summary>The comic made again from the buffer's lines.</summary>
    public void Replay(IEnumerable<Line> lines)
    {
        comic.Clear();
        heard.Take();
        Panels.Clear();
        lastId = 0;
        var list = lines.ToList();
        if (list.Count > 0 || model.Members(Buffer).Length > 0) Title();
        foreach (var l in list) Feed(l);
        Drain();
    }

    public void Relook(string nick, string look) => comic.Relook(nick, look);

    /// <summary>The panels of a picture, drawn again (it came).</summary>
    public void Redraw(string url)
    {
        for (int i = 0; i < Panels.Count; i++)
            if (Panels[i].Panel.Url == url) Panels[i] = new PanelItem(Panels[i].Panel);
    }

    public void Clear()
    {
        comic.Clear();
        heard.Take();
        Panels.Clear();
    }

    /// <summary>The last line fed: a line that comes again (made from the core's lines while
    /// its event waited for the UI thread) is not said twice.</summary>
    private ulong lastId;

    public void Add(Line line)
    {
        if (line.Id <= lastId) return;
        if (Panels.Count == 0) Title();
        Feed(line);
        Drain();
    }

    public void TitleIfNew()
    {
        if (Panels.Count != 0) return;
        Title();
        Drain();
    }

    private void Title()
    {
        var me = model.MyNick(Network);
        var isup = model.Isupport(Network);
        var members = model.Members(Buffer)
            .OrderBy(m => isup?.Rank(m.Prefix) ?? 99)
            .ThenBy(m => m.Nick.ToLowerInvariant())
            .Select(m => m.Nick)
            .Where(n => n != me);
        comic.Title(model.BufferName(Buffer), new[] { me }.Concat(members).ToArray(), 0);
    }

    private void Feed(Line line)
    {
        lastId = Math.Max(lastId, line.Id);
        var when = line.Time;
        var text = BalloonCoreMethods.LineWords(line, model.BufferName(Buffer), model.Language);
        switch (line.Kind)
        {
            case LineKind.Privmsg or LineKind.Action:
                if (line.Kind == LineKind.Privmsg && AppearsAs(line.Text) is { } name)
                {
                    if (model.Cast.SetLook(line.Nick, name) is { } got)
                    {
                        comic.Relook(line.Nick, got);
                        if (!line.Own) comic.Event($"{line.Nick} appears as {got}", when);
                    }
                    return;
                }
                // a Matrix picture: a panel of its own
                if (AppModel.ShowsMedia(line) && !line.Deleted)
                {
                    comic.Image(line.Nick, AppModel.MediaUrl(Buffer, line.Msgid), when);
                    return;
                }
                var said = line.Deleted ? "xxxxxxxxxxxx" : line.Code == "undecryptable" ? text ?? "" : line.Text;
                comic.SayLine(line.Nick, said, line.Kind == LineKind.Action, when, line.Highlight,
                    line.Id.ToString(), "", "");
                // linked pictures, when the user wants them
                if (model.Bool("image_previews") && !line.Deleted)
                    foreach (var url in AppModel.ImageLinks(line.Text)) comic.Image(line.Nick, url, when);
                break;
            case LineKind.Notice when !string.IsNullOrEmpty(line.Nick):
                comic.Say(line.Nick, line.Text.StartsWith('(') ? line.Text : $"({line.Text})", false, when, false);
                break;
            case LineKind.Join or LineKind.Part or LineKind.Quit or LineKind.Nick:
                if (model.Str("joins") == "hide") break;
                if (text != null && !(line.Own && line.Kind == LineKind.Join)) comic.Event(text, when);
                break;
            case LineKind.Kick or LineKind.Topic:
                if (text != null) comic.Event(text, when);
                break;
        }
    }

    /// <summary>The panels the engine made or changed: into the list.</summary>
    private void Drain()
    {
        foreach (var (p, isNew) in heard.Take())
        {
            if (isNew || Panels.Count == 0)
            {
                Panels.Add(new PanelItem(p));
                continue;
            }
            var i = Panels.ToList().FindLastIndex(x => x.Panel.Seq == p.Seq);
            if (i >= 0) Panels[i] = new PanelItem(p);
            else Panels.Add(new PanelItem(p));
        }
        while (Panels.Count > 600) Panels.RemoveAt(0);
    }

    [GeneratedRegex(@"^#\s*appears\s+as\s+([A-Za-z0-9_\-]+)\.?\s*$", RegexOptions.IgnoreCase)]
    private static partial Regex AppearsRe();

    /// <summary>"#appears as name" (what /appear says), as the core's comic::text::appears_as.</summary>
    private static string? AppearsAs(string text)
    {
        var m = AppearsRe().Match(text.Trim());
        return m.Success ? m.Groups[1].Value.ToLowerInvariant() : null;
    }

    /// <summary>What the engine made during a call (it calls on the caller's thread).</summary>
    private sealed class Heard(Session session, ulong buffer) : ComicListener
    {
        private readonly List<(Panel, bool)> made = new();

        public void OnPanel(Panel panel, bool isNew)
        {
            lock (made) made.Add((panel, isNew));
        }

        public bool IsMember(string nick) =>
            session.Members(buffer).Any(m => string.Equals(m.Nick, nick, StringComparison.OrdinalIgnoreCase));

        public List<(Panel, bool)> Take()
        {
            lock (made)
            {
                var m = made.ToList();
                made.Clear();
                return m;
            }
        }
    }
}

/// <summary>A panel as the grid shows it.</summary>
public sealed class PanelItem
{
    internal PanelItem(Panel p) => Panel = p;
    internal Panel Panel { get; }
}
