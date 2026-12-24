using System.Collections.ObjectModel;
using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Dispatching;
using uniffi.balloon_core;

namespace SloppyBalloon.Model;

/// <summary>
/// The app's state on the core: the settings, the networks (IRC directly, The Lounge), and
/// what the core tells, put on the UI thread as collections the views show.
/// </summary>
internal sealed class AppModel
{
    public const uint MaxLines = 5000;

    private readonly DispatcherQueue ui;
    private readonly Settings settings;
    private readonly Session session;
    private readonly Dictionary<string, object> backends = new();
    private readonly Dictionary<ulong, string> configOfNetwork = new();
    private readonly Dictionary<ulong, ObservableCollection<LineItem>> lines = new();
    private readonly Dictionary<ulong, ComicBuf> comics = new();
    private readonly Dictionary<string, ComicRenderer> renderers = new();

    /// <summary>The characters, and who looks like whom.</summary>
    internal ArtLibrary Art { get; }
    internal Cast Cast { get; }

    /// <summary>The channel list: each network's server window first, then its buffers.</summary>
    public ObservableCollection<BufferItem> Buffers { get; } = new();

    /// <summary>The language of the core's texts ("nl", "en", ...).</summary>
    public string Language { get; }

    /// <summary>The buffer the window shows changed, or what it is (its topic, its name).</summary>
    public event Action<ulong>? BufferChanged;

    /// <summary>The core asks to show a buffer (a channel joined, a query opened).</summary>
    public event Action<ulong>? WantOpen;

    /// <summary>Something to tell about an account (signing in failed, say): its name, the
    /// text, and whether it is an error. An empty text: all is well again.</summary>
    public event Action<string, string, bool>? Status;

    public static string DataDir
    {
        get
        {
            var d = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "SloppyBalloon");
            Directory.CreateDirectory(d);
            return d;
        }
    }

    public AppModel(DispatcherQueue ui)
    {
        this.ui = ui;
        settings = Settings.Open(Path.Combine(DataDir, "settings.json"), new Vault());
        var lang = Get("language")?.GetValue<string>() ?? "";
        Language = string.IsNullOrEmpty(lang) || lang == "auto" ? CultureInfo.CurrentUICulture.TwoLetterISOLanguageName : lang;
        session = new Session(new Listener(e => ui.TryEnqueue(() => OnModel(e))));
        // the art next to the app (copied there when it is built)
        Art = new ArtLibrary(Path.Combine(AppContext.BaseDirectory, "art"));
        var names = Art.Names();
        var me = Get("my_character")?.GetValue<string>() ?? "";
        Cast = new Cast(names, names.Contains(me) ? me : null);
    }

    // ------------------------------------------------------------ the comic

    public string ComicFont => Get("comic_font")?.GetValue<string>() is { Length: > 0 } f ? f : "Comic Relief";

    public double ComicSize => Get("comic_font_size")?.GetValue<double>() is > 0 and var s ? s : 11;

    internal string MyNick(ulong network) => session.Networks().FirstOrDefault(n => n.Id == network)?.Nick ?? "";

    internal Member[] Members(ulong buffer) => session.Members(buffer);

    internal ISupport? Isupport(ulong network) => session.Isupport(network);

    internal string BufferName(ulong buffer) => Buffers.FirstOrDefault(b => b.Id == buffer)?.info.Name ?? "";

    /// <summary>The comic of a buffer, made from its lines the first time.</summary>
    internal ComicBuf Comic(ulong buffer)
    {
        if (!comics.TryGetValue(buffer, out var c))
        {
            var network = Buffers.FirstOrDefault(b => b.Id == buffer)?.Network ?? 0;
            c = new ComicBuf(this, session, buffer, network);
            c.Replay(session.Lines(buffer, MaxLines));
            comics[buffer] = c;
        }
        return c;
    }

    /// <summary>The renderer for the default background, made once.</summary>
    internal ComicRenderer Renderer(bool dark)
    {
        var key = $"{ComicFont}|{ComicSize}|{dark}";
        if (renderers.TryGetValue(key, out var r)) return r;
        // the classic paper of the other apps (app/src/theme.rs)
        var theme = dark
            ? new ComicTheme(new[] { 0.87, 0.87, 0.85 }, new[] { 0.13, 0.13, 0.14 }, new[] { 0.62, 0.62, 0.62 }, true)
            : new ComicTheme(new[] { 0.0, 0.0, 0.0 }, new[] { 1.0, 1.0, 1.0 }, new[] { 0.35, 0.35, 0.35 }, false);
        r = new ComicRenderer(Art, ComicFont, ComicSize, theme, Art.DefaultBackground(),
            Get("name_tags")?.GetValue<bool>() ?? true,
            new ComicWords(T("Starring"), T("{nick} shares:"), T("Loading picture…"), T("No picture")));
        renderers[key] = r;
        return r;
    }

    /// <summary>A text of the app, in its language.</summary>
    public string T(string text) => BalloonCoreMethods.Translate(Language, text);

    // ------------------------------------------------------------ settings

    private JsonNode? Get(string key) => JsonNode.Parse(settings.Get(key));

    private void Put(string key, JsonNode? value)
    {
        if (settings.Set(key, value?.ToJsonString() ?? "null")) settings.Save();
    }

    public List<JsonObject> Configs =>
        (Get("networks") as JsonArray)?.OfType<JsonObject>().ToList() ?? new();

    private JsonObject? Config(string id) => Configs.FirstOrDefault(c => S(c, "id") == id);

    private static string S(JsonObject c, string key) =>
        c[key] is JsonValue v && v.TryGetValue<string>(out var s) ? s : "";

    private static bool B(JsonObject c, string key, bool dflt) =>
        c[key] is JsonValue v && v.TryGetValue<bool>(out var b) ? b : dflt;

    private void EditConfig(string id, Action<JsonObject> change)
    {
        var all = Configs;
        var c = all.FirstOrDefault(x => S(x, "id") == id);
        if (c == null) return;
        change(c);
        Put("networks", new JsonArray(all.Select(x => (JsonNode)x.DeepClone()).ToArray()));
    }

    // ------------------------------------------------------------ networks

    /// <summary>Connect the networks in the settings.</summary>
    public void Start()
    {
        foreach (var c in Configs) StartBackend(c);
    }

    /// <summary>A network the user added: kept, and connected.</summary>
    public void AddNetwork(JsonObject cfg)
    {
        cfg["id"] = settings.NewNetworkId();
        var all = Configs.Select(x => (JsonNode)x.DeepClone()).ToList();
        all.Add(cfg.DeepClone());
        Put("networks", new JsonArray(all.ToArray()));
        if (Config(S(cfg, "id")) is { } saved) StartBackend(saved);
    }

    private void StartBackend(JsonObject cfg)
    {
        var id = S(cfg, "id");
        var auto = B(cfg, "autoconnect", true);
        switch (S(cfg, "type"))
        {
            case "lounge":
                var lc = new LoungeConfig(
                    Url: S(cfg, "url"), User: S(cfg, "user"),
                    Password: Opt(S(cfg, "password")), Token: Opt(S(cfg, "token")),
                    VerifyTls: B(cfg, "verify_tls", true), QuietAfterSecs: 90);
                var a = new LoungeAccount(session, lc, new LoungeEvents(e => ui.TryEnqueue(() => OnLounge(id, e))));
                backends[id] = a;
                if (auto) a.Connect();
                break;
            case "matrix":
                var m = new MatrixAccount(session, MatrixConfigOf(cfg), new MatrixEvents(e => ui.TryEnqueue(() => OnMatrix(id, e))));
                backends[id] = m;
                Claim(m.Network(), id);
                if (auto) m.Connect();
                break;
            default:
                var n = new IrcNetwork(session, IrcConfigOf(cfg));
                backends[id] = n;
                Claim(n.Id(), id);
                if (auto) n.Connect();
                break;
        }
    }

    private MatrixConfig MatrixConfigOf(JsonObject cfg)
    {
        var id = S(cfg, "id");
        // the passphrase of the account's store: made once, kept with the other secrets
        var passphrase = S(cfg, "store_passphrase");
        if (string.IsNullOrEmpty(passphrase))
        {
            passphrase = Convert.ToHexString(System.Security.Cryptography.RandomNumberGenerator.GetBytes(32));
            var p = passphrase;
            EditConfig(id, c => c["store_passphrase"] = p);
        }
        var store = Path.Combine(DataDir, "matrix", id);
        Directory.CreateDirectory(store);
        return new MatrixConfig(S(cfg, "homeserver"), S(cfg, "name"), S(cfg, "user"), S(cfg, "password"),
            S(cfg, "session"), store, passphrase, $"Sloppy Balloon ({Environment.MachineName})");
    }

    private string NameOf(string id) => Config(id) is { } c ? S(c, "name") : "";

    private void OnMatrix(string id, MatrixEvent e)
    {
        switch (e)
        {
            case MatrixEvent.Session s:
                // signed in: the session from now on, not the password
                EditConfig(id, c => { c["session"] = s.SessionValue; c["password"] = ""; });
                Status?.Invoke(NameOf(id), "", false);
                break;
            case MatrixEvent.OpenUrl o:
                // signing in on the server's own page (OIDC): the browser comes back to the core
                _ = Windows.System.Launcher.LaunchUriAsync(new Uri(o.Url));
                Status?.Invoke(NameOf(id), T("Sign in in your browser"), false);
                break;
            case MatrixEvent.LoginFailed f:
                Status?.Invoke(NameOf(id), T("Login failed: {e}").Replace("{e}", f.Message), true);
                break;
            case MatrixEvent.Failed f:
                Status?.Invoke(NameOf(id), f.Message, true);
                break;
        }
    }

    private static string? Opt(string s) => string.IsNullOrEmpty(s) ? null : s;

    private IrcConfig IrcConfigOf(JsonObject cfg)
    {
        var tls = B(cfg, "tls", true);
        int port = cfg["port"] is JsonValue pv && pv.TryGetValue<int>(out var p) ? p
            : int.TryParse(S(cfg, "port"), out var ps) ? ps : 0;
        if (port <= 0 || port > 65535) port = tls ? 6697 : 6667;
        var conn = new ConnConfig(
            Host: S(cfg, "host"), Port: (ushort)port, Tls: tls, Nick: Opt(S(cfg, "nick")) ?? "balloon",
            VerifyTls: B(cfg, "verify_tls", true), Password: Opt(S(cfg, "password")),
            AltNick: Opt(S(cfg, "alt_nick")), Username: Opt(S(cfg, "username")),
            Realname: Opt(S(cfg, "realname")), SaslUser: Opt(S(cfg, "sasl_user")),
            SaslPassword: Opt(S(cfg, "sasl_password")), FallbackEncoding: Opt(S(cfg, "fallback_encoding")));
        var autojoin = (cfg["autojoin"] as JsonArray)?.Select(x => x?.GetValue<string>() ?? "").ToArray() ?? Array.Empty<string>();
        var ignore = (cfg["ignore"] as JsonArray)?.Select(x => x?.GetValue<string>() ?? "").ToArray() ?? Array.Empty<string>();
        var words = (Get("highlight_words") as JsonArray)?.Select(x => x?.GetValue<string>() ?? "").ToArray() ?? Array.Empty<string>();
        return new IrcConfig(conn, Opt(S(cfg, "name")), autojoin, Get("show_motd")?.GetValue<bool>() ?? true,
            words, "Sloppy Balloon", ignore);
    }

    /// <summary>A network the core made before its backend was known.</summary>
    private void Claim(ulong network, string id) => configOfNetwork[network] = id;

    private object? BackendOf(ulong buffer)
    {
        var item = Buffers.FirstOrDefault(b => b.Id == buffer);
        if (item == null) return null;
        if (configOfNetwork.TryGetValue(item.Network, out var id) && backends.TryGetValue(id, out var b)) return b;
        // a Lounge account has many networks: the one that has it
        return backends.Values.OfType<LoungeAccount>().FirstOrDefault(a => a.Networks().Contains(item.Network));
    }

    private void OnLounge(string id, LoungeEvent e)
    {
        switch (e)
        {
            case LoungeEvent.LoginFailed:
                Status?.Invoke(NameOf(id), T("Login failed"), true);
                break;
            case LoungeEvent.Connected:
                Status?.Invoke(NameOf(id), "", false);
                break;
            case LoungeEvent.Token t:
                // signed in: the token from now on, not the password
                EditConfig(id, c => { c["token"] = t.TokenValue; c["password"] = ""; });
                break;
        }
    }

    // ------------------------------------------------------------ what the user does

    public ObservableCollection<LineItem> Lines(ulong buffer)
    {
        if (!lines.TryGetValue(buffer, out var l))
        {
            l = new ObservableCollection<LineItem>();
            var name = Buffers.FirstOrDefault(b => b.Id == buffer)?.info.Name ?? "";
            foreach (var line in session.Lines(buffer, MaxLines))
                if (Item(line, name) is { } item) l.Add(item);
            lines[buffer] = l;
        }
        return l;
    }

    private LineItem? Item(Line line, string bufferName)
    {
        var w = BalloonCoreMethods.LineWords(line, bufferName, Language);
        return w == null ? null : new LineItem(line, w);
    }

    /// <summary>The user looks at buffer.</summary>
    public void Opened(ulong buffer)
    {
        switch (BackendOf(buffer))
        {
            case IrcNetwork n: n.SetActive(buffer); break;
            case LoungeAccount a: a.Open(buffer); break;
            case MatrixAccount m: m.Seen(buffer); break;
        }
    }

    /// <summary>A line typed in buffer: a message, or a command.</summary>
    public void Input(ulong buffer, string text)
    {
        if (string.IsNullOrEmpty(text)) return;
        Input? result = BackendOf(buffer) switch
        {
            IrcNetwork n => n.Input(buffer, text),
            LoungeAccount a => a.Input(buffer, text),
            MatrixAccount m => m.Input(buffer, text),
            _ => null,
        };
        switch (result)
        {
            case uniffi.balloon_core.Input.Open o: WantOpen?.Invoke(o.Buffer); break;
            case uniffi.balloon_core.Input.Clear c: lines.Remove(c.Buffer); BufferChanged?.Invoke(c.Buffer); break;
            case uniffi.balloon_core.Input.Close c: Close(c.Buffer); break;
        }
    }

    public void Close(ulong buffer)
    {
        switch (BackendOf(buffer))
        {
            case IrcNetwork n: n.Close(buffer, null); break;
            case LoungeAccount a: a.Close(buffer); break;
            case MatrixAccount: Input(buffer, "/part"); break;
        }
    }

    /// <summary>Older messages, when the user reads back to the top.</summary>
    public void More(ulong buffer)
    {
        switch (BackendOf(buffer))
        {
            case LoungeAccount a: a.More(buffer); break;
            case MatrixAccount m: m.More(buffer); break;
        }
    }

    // ------------------------------------------------------------ what the core tells

    private void OnModel(ModelEvent e)
    {
        switch (e)
        {
            case ModelEvent.BufferAdded b:
                Add(b.Buffer);
                break;
            case ModelEvent.BufferRemoved r:
                if (Buffers.FirstOrDefault(x => x.Id == r.Buffer) is { } gone) Buffers.Remove(gone);
                lines.Remove(r.Buffer);
                comics.Remove(r.Buffer);
                break;
            case ModelEvent.BufferChanged c:
                Buffers.FirstOrDefault(x => x.Id == c.Buffer.Id)?.Update(c.Buffer);
                BufferChanged?.Invoke(c.Buffer.Id);
                break;
            case ModelEvent.NetworkRemoved n:
                foreach (var x in Buffers.Where(x => x.Network == n.Network).ToList()) Buffers.Remove(x);
                break;
            case ModelEvent.LineAdded l:
                // a line the list already has (it was made from the core's lines while this
                // event waited for the UI thread): once is enough
                if (lines.TryGetValue(l.Buffer, out var list) && (list.Count == 0 || l.Line.Id > list[^1].Id))
                {
                    var name = Buffers.FirstOrDefault(b => b.Id == l.Buffer)?.info.Name ?? "";
                    if (Item(l.Line, name) is { } item) list.Add(item);
                    while (list.Count > MaxLines) list.RemoveAt(0);
                }
                if (comics.TryGetValue(l.Buffer, out var cb)) cb.Add(l.Line);
                break;
            case ModelEvent.LineChanged l:
                if (lines.TryGetValue(l.Buffer, out var ll))
                {
                    var i = ll.ToList().FindLastIndex(x => x.Id == l.Line.Id);
                    var name = Buffers.FirstOrDefault(b => b.Id == l.Buffer)?.info.Name ?? "";
                    if (i >= 0 && Item(l.Line, name) is { } item) ll[i] = item;
                }
                break;
            case ModelEvent.Cleared c:
                lines.Remove(c.Buffer);
                if (comics.TryGetValue(c.Buffer, out var cc)) cc.Clear();
                BufferChanged?.Invoke(c.Buffer);
                break;
            case ModelEvent.Rewritten r:
                // older lines came in between: the buffer anew
                lines.Remove(r.Buffer);
                if (comics.TryGetValue(r.Buffer, out var rc)) rc.Replay(session.Lines(r.Buffer, MaxLines));
                BufferChanged?.Invoke(r.Buffer);
                break;
            case ModelEvent.MembersReset m:
                if (comics.TryGetValue(m.Buffer, out var mc)) mc.TitleIfNew();
                break;
            case ModelEvent.NetworkChanged n:
                Cast.AddSelfNick(n.Network.Nick);
                break;
            case ModelEvent.WantOpen w:
                WantOpen?.Invoke(w.Buffer);
                break;
        }
    }

    /// <summary>A buffer in the list: after the others of its network, the server window first.</summary>
    private void Add(BufferInfo b)
    {
        if (Buffers.Any(x => x.Id == b.Id)) return;
        var item = new BufferItem(b);
        int at = Buffers.Count;
        var last = -1;
        for (int i = 0; i < Buffers.Count; i++)
            if (Buffers[i].Network == b.Network) last = i;
        if (last >= 0) at = b.Kind == BufferKind.Server ? Buffers.ToList().FindIndex(x => x.Network == b.Network) : last + 1;
        Buffers.Insert(at, item);
    }

    private sealed class Listener(Action<ModelEvent> on) : ModelListener
    {
        public void OnModel(ModelEvent e) => on(e);
    }

    private sealed class MatrixEvents(Action<MatrixEvent> on) : MatrixListener
    {
        public void OnEvent(MatrixEvent e) => on(e);
    }

    private sealed class LoungeEvents(Action<LoungeEvent> on) : LoungeListener
    {
        public void OnEvent(LoungeEvent e) => on(e);
    }
}
