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
internal sealed partial class AppModel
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

    /// <summary>Someone said something where the user was not looking: for a notification.</summary>
    public event Action<BufferItem, Line>? LineHeard;

    /// <summary>A Matrix account must sign in again (its id, what went wrong).</summary>
    public event Action<string, string>? SignInFailed;


    /// <summary>A network's status changed (connected, reconnecting...).</summary>
    public event Action<ulong>? NetworkStatus;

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

    /// <summary>The members of a buffer in the order of the list: by rank, then by name.</summary>
    public List<MemberItem> SortedMembers(ulong buffer)
    {
        var network = Buffers.FirstOrDefault(b => b.Id == buffer)?.Network ?? 0;
        var isup = session.Isupport(network);
        return session.Members(buffer)
            .OrderBy(m => isup?.Rank(m.Prefix) ?? (m.Prefix.Length > 0 ? 0u : 99u))
            .ThenBy(m => m.Nick.ToLowerInvariant())
            .Select(m => new MemberItem(m)).ToList();
    }

    /// <summary>Whether the user may op, kick and ban where buffer is (half-op or more).</summary>
    public bool IsOperator(ulong buffer)
    {
        var network = Buffers.FirstOrDefault(b => b.Id == buffer)?.Network ?? 0;
        var me = MyNick(network);
        var p = session.Members(buffer).FirstOrDefault(m => string.Equals(m.Nick, me, StringComparison.OrdinalIgnoreCase))?.Prefix ?? "";
        return p.IndexOfAny(new[] { '~', '&', '@', '%' }) >= 0;
    }

    /// <summary>Who is in a buffer changed.</summary>
    public event Action<ulong>? MembersChanged;

    /// <summary>Who is typing in a buffer (nicks; empty: nobody).</summary>
    public event Action<ulong, string[]>? Typing;

    /// <summary>The user types in buffer (or stopped): told to those who show it (Matrix).</summary>
    public void SetTyping(ulong buffer, bool typing)
    {
        if (!Bool("send_typing")) return;
        if (BackendOf(buffer) is MatrixAccount m) m.Typing(buffer, typing);
    }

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

    /// <summary>Whether the comic is dark: always, never, or as the system is.</summary>
    public bool ComicDark(bool systemDark) => Str("comic_dark") switch
    {
        "dark" => true,
        "light" => false,
        _ => systemDark,
    };

    /// <summary>The renderer for a background, made once.</summary>
    internal ComicRenderer Renderer(bool dark, string background)
    {
        var key = $"{ComicFont}|{ComicSize}|{dark}|{background}";
        if (renderers.TryGetValue(key, out var r)) return r;
        var paper = ComicPaper.Named(Str("comic_theme"));
        r = new ComicRenderer(Art, ComicFont, ComicSize, paper.Theme(dark), background,
            Bool("name_tags"),
            new ComicWords(T("Starring"), T("{nick} shares:"), T("Loading picture…"), T("No picture")));
        renderers[key] = r;
        return r;
    }

    /// <summary>A text of the app, in its language.</summary>
    public string T(string text) => BalloonCoreMethods.Translate(Language, text);

    // ------------------------------------------------------------ settings

    public JsonNode? Get(string key) => JsonNode.Parse(settings.Get(key));

    private void Put(string key, JsonNode? value)
    {
        if (settings.Set(key, value?.ToJsonString() ?? "null")) settings.Save();
    }

    /// <summary>A setting changed (its key): the views follow.</summary>
    public event Action<string>? SettingChanged;

    public JsonNode? Value(string key) => Get(key);

    public string Str(string key) => Get(key) is JsonValue v && v.TryGetValue<string>(out var s) ? s : "";

    public bool Bool(string key) => Get(key) is JsonValue v && v.TryGetValue<bool>(out var b) && b;

    public double Num(string key) => Get(key) is JsonValue v && v.TryGetValue<double>(out var d) ? d : 0;

    public string[] List(string key) =>
        (Get(key) as JsonArray)?.Select(x => x is JsonValue v && v.TryGetValue<string>(out var s) ? s : "").ToArray() ?? Array.Empty<string>();

    /// <summary>A setting the user changed: kept, and passed on to what uses it.</summary>
    public void Set(string key, JsonNode? value)
    {
        Put(key, value);
        switch (key)
        {
            case "comic_font_size" or "comic_theme" or "comic_dark" or "name_tags" or "default_background" or "backgrounds":
                renderers.Clear();
                break;
            case "extra_rules":
                comics.Clear();
                break;
            case "my_character":
                if (Art.Names().Contains(Str(key))) Cast.SetSelfLook(Str(key));
                foreach (var m in backends.Values.OfType<MatrixAccount>())
                    if (Bool("announce_character")) m.SetCharacter(Str(key));
                comics.Clear();
                break;
            case "joins" or "mirc_colors" or "nick_colors" or "show_timestamps":
                lines.Clear();
                comics.Clear();
                break;
            case "image_previews" or "link_previews":
                PreviewsChanged();
                break;
            case "show_motd" or "highlight_words":
                foreach (var (id, b) in backends)
                    if (b is IrcNetwork n && Config(id) is { } c) n.SetConfig(IrcConfigOf(c));
                break;
        }
        SettingChanged?.Invoke(key);
    }

    /// <summary>"network/buffer" in lower case: how the settings name a buffer.</summary>
    public string Key(ulong buffer)
    {
        var b = Buffers.FirstOrDefault(x => x.Id == buffer);
        if (b == null) return "";
        var net = session.Networks().FirstOrDefault(n => n.Id == b.Network)?.Name ?? "";
        return $"{net}/{b.info.Name}".ToLowerInvariant();
    }

    public string? PerBuffer(string setting, ulong buffer) =>
        (Get(setting) as JsonObject)?[Key(buffer)] is JsonValue v && v.TryGetValue<string>(out var s) ? s : null;

    public void SetPerBuffer(string setting, ulong buffer, string value)
    {
        var o = Get(setting) as JsonObject ?? new JsonObject();
        o[Key(buffer)] = value;
        Set(setting, o);
    }

    /// <summary>Muted: new messages give no count; mentions still do.</summary>
    public bool IsMuted(ulong buffer)
    {
        if (Buffers.FirstOrDefault(x => x.Id == buffer)?.info.Muted is bool m) return m;
        return List("muted").Contains(Key(buffer));
    }

    public void SetMuted(ulong buffer, bool on)
    {
        var k = Key(buffer);
        Set("muted", new JsonArray(List("muted").Where(x => x != k).Concat(on ? new[] { k } : Array.Empty<string>())
            .Select(x => (JsonNode)JsonValue.Create(x)!).ToArray()));
        if (BackendOf(buffer) is LoungeAccount a) a.SetMuted(buffer, on);
        if (Buffers.FirstOrDefault(x => x.Id == buffer) is { } item) { item.Muted = on; if (on) item.MarkRead(); }
    }

    /// <summary>The comic's background in a buffer.</summary>
    public string Background(ulong buffer)
    {
        var all = Art.Backgrounds();
        var def = Str("default_background");
        var name = PerBuffer("backgrounds", buffer) ?? (string.IsNullOrEmpty(def) ? Art.DefaultBackground() : def);
        return all.Contains(name) ? name : Art.DefaultBackground();
    }

    /// <summary>Whether a buffer shows its comic (else its text).</summary>
    public bool ShowsComic(ulong buffer)
    {
        var b = Buffers.FirstOrDefault(x => x.Id == buffer);
        if (b == null || b.IsServer) return false;
        return (PerBuffer("views", buffer) ?? Str("default_view")) != "text";
    }

    public void SetShowsComic(ulong buffer, bool on) => SetPerBuffer("views", buffer, on ? "comic" : "text");

    public void ForgetSecrets(string id) => settings.ForgetSecrets(id);

    public List<JsonObject> Configs =>
        (Get("networks") as JsonArray)?.OfType<JsonObject>().ToList() ?? new();

    private JsonObject? Config(string id) => Configs.FirstOrDefault(c => S(c, "id") == id);

    private static string S(JsonObject c, string key) =>
        c[key] is JsonValue v && v.TryGetValue<string>(out var s) ? s : "";

    private static bool B(JsonObject c, string key, bool dflt) =>
        c[key] is JsonValue v && v.TryGetValue<bool>(out var b) ? b : dflt;

    /// <summary>The networks are read, changed and written by one at a time (a renewed
    /// Matrix session is kept from the core's thread).</summary>
    private readonly object editing = new();

    private void EditConfig(string id, Action<JsonObject> change)
    {
        lock (editing)
        {
            var all = Configs;
            var c = all.FirstOrDefault(x => S(x, "id") == id);
            if (c == null) return;
            change(c);
            Put("networks", new JsonArray(all.Select(x => (JsonNode)x.DeepClone()).ToArray()));
        }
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

    /// <summary>A network changed in the settings: its backend anew.</summary>
    public void ChangeNetwork(string id, JsonObject cfg)
    {
        EditConfig(id, c =>
        {
            foreach (var (k, v) in cfg) c[k] = v?.DeepClone();
        });
        StopBackend(id);
        if (Config(id) is { } saved) StartBackend(saved);
    }

    /// <summary>A Matrix account signed in anew: its session forgotten, so the server asks
    /// again (in the browser, or with the password the user gives).</summary>
    public void SignInAgain(string id) => ChangeNetwork(id, new JsonObject { ["session"] = "" });

    public bool IsMatrixAccount(string id) => backends.GetValueOrDefault(id) is MatrixAccount;

    public void RemoveNetwork(string id)
    {
        StopBackend(id);
        Put("networks", new JsonArray(Configs.Where(c => S(c, "id") != id).Select(x => (JsonNode)x.DeepClone()).ToArray()));
        settings.ForgetSecrets(id);
        try
        {
            var store = Path.Combine(DataDir, "matrix", id);
            if (Directory.Exists(store)) Directory.Delete(store, true);
        }
        catch (IOException)
        {
        }
    }

    private void StopBackend(string id)
    {
        if (!backends.Remove(id, out var b)) return;
        switch (b)
        {
            case IrcNetwork n: n.Disconnect("Sloppy Balloon", false); n.Remove(); break;
            case LoungeAccount a: a.Disconnect(false); a.Remove(); break;
            case MatrixAccount m: m.Remove(); break;
        }
        foreach (var (net, cid) in configOfNetwork.Where(x => x.Value == id).ToList())
        {
            configOfNetwork.Remove(net);
            foreach (var x in Buffers.Where(x => x.Network == net).ToList()) Drop(x.Id);
        }
    }

    private void Drop(ulong buffer)
    {
        if (Buffers.FirstOrDefault(x => x.Id == buffer) is { } gone) Buffers.Remove(gone);
        lines.Remove(buffer);
        comics.Remove(buffer);
    }

    /// <summary>The settings' id of the network a buffer is on.</summary>
    public string? ConfigIdOf(ulong buffer)
    {
        var item = Buffers.FirstOrDefault(b => b.Id == buffer);
        if (item == null) return null;
        if (configOfNetwork.TryGetValue(item.Network, out var id)) return id;
        foreach (var (cid, b) in backends)
            if (b is LoungeAccount a && a.Networks().Contains(item.Network)) return cid;
        return null;
    }

    public JsonObject? ConfigOf(ulong buffer) => ConfigIdOf(buffer) is { } id ? Config(id) : null;

    public bool IsConnected(string id) => backends.GetValueOrDefault(id) switch
    {
        IrcNetwork n => n.IsConnected(),
        LoungeAccount a => a.IsConnected(),
        MatrixAccount m => m.IsConnected(),
        _ => false,
    };

    public void Connect(string id, bool on)
    {
        switch (backends.GetValueOrDefault(id))
        {
            case IrcNetwork n: if (on) n.Connect(); else n.Disconnect("Sloppy Balloon", false); break;
            case LoungeAccount a: if (on) a.Connect(); else a.Disconnect(false); break;
            case MatrixAccount m: if (on) m.Connect(); else m.Disconnect(); break;
        }
    }

    public bool IsIrc(ulong buffer) => BackendOf(buffer) is IrcNetwork;
    public bool IsLounge(ulong buffer) => BackendOf(buffer) is LoungeAccount;
    public bool IsMatrix(ulong buffer) => BackendOf(buffer) is MatrixAccount;

    /// <summary>A channel joined (on IRC or The Lounge: /join; on Matrix: an address).</summary>
    /// <summary>An IRC network's channel list came (its server buffer, the channels).</summary>
    public event Action<ulong, ChannelInfo[]>? ChannelsCame;

    /// <summary>The network's channels asked for (IRC; false: it cannot list them).</summary>
    public bool RequestChannels(ulong onBuffer)
    {
        if (BackendOf(onBuffer) is not IrcNetwork n) return false;
        n.RequestChannels();
        return true;
    }

    /// <summary>Public rooms asked for (Matrix; a RoomsFound comes).</summary>
    public bool FindRooms(ulong onBuffer, string search, string server = "")
    {
        if (BackendOf(onBuffer) is not MatrixAccount m) return false;
        m.FindRooms(search, server);
        return true;
    }

    public void Join(ulong onBuffer, string channel)
    {
        channel = channel.Trim();
        if (channel.Length == 0) return;
        switch (BackendOf(onBuffer))
        {
            case MatrixAccount m: m.JoinRoom(channel); break;
            default:
                if (!channel.StartsWith('#') && !channel.StartsWith('&')) channel = "#" + channel;
                Input(onBuffer, "/join " + channel);
                break;
        }
    }

    /// <summary>The status of a network, in words ("Connected", "Reconnecting in 10 s").</summary>
    public string StatusOf(ulong network)
    {
        var n = session.Networks().FirstOrDefault(x => x.Id == network);
        return n == null ? "" : BalloonCoreMethods.StatusWords(n.Status, Language).Text;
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
                var m = new MatrixAccount(session, MatrixConfigOf(cfg), new MatrixEvents(e =>
                {
                    // a renewed session is kept at once, on the core's thread: its old token is
                    // used up, and if the app ended before keeping the new one the server would
                    // see the old one used again and end the session
                    if (e is MatrixEvent.Session s) KeepSession(id, s.SessionValue);
                    ui.TryEnqueue(() => OnMatrix(id, e));
                }));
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

    /// <summary>A Matrix account's keys, as it last told them.</summary>
    public sealed record Security(string Recovery, bool Verified);

    private readonly Dictionary<string, Security> security = new();
    private readonly Dictionary<string, string[]> matrixIgnored = new();

    public Security? SecurityOf(string id) => security.GetValueOrDefault(id);

    public MatrixAccount? Matrix(string id) => backends.GetValueOrDefault(id) as MatrixAccount;

    /// <summary>The Matrix accounts: (settings id, name).</summary>
    public IEnumerable<(string, string)> MatrixAccounts() =>
        backends.Where(b => b.Value is MatrixAccount).Select(b => (b.Key, NameOf(b.Key)));

    /// <summary>Matrix's keys changed, a recovery key was made, a verification goes on, an
    /// invitation came: for the window to show.</summary>
    public event Action<string, MatrixEvent>? MatrixNews;

    /// <summary>An IRC network's ignore list: a mask added or taken away (the core is told).</summary>
    public void SetIgnored(string id, string mask, bool on)
    {
        EditConfig(id, c =>
        {
            var list = (c["ignore"] as JsonArray)?.Select(x => x?.GetValue<string>() ?? "").Where(x => x.Length > 0 && x != mask).ToList() ?? new();
            if (on) list.Add(mask);
            c["ignore"] = new JsonArray(list.Select(x => (JsonNode)JsonValue.Create(x)!).ToArray());
        });
        if (backends.GetValueOrDefault(id) is IrcNetwork n && Config(id) is { } cfg) n.SetConfig(IrcConfigOf(cfg));
    }

    /// <summary>Whether nick is ignored where buffer is (IRC: by the masks; Matrix: by account).</summary>
    public bool IsIgnored(ulong buffer, string nick)
    {
        if (ConfigIdOf(buffer) is not { } id) return false;
        var member = session.Members(buffer).FirstOrDefault(x => string.Equals(x.Nick, nick, StringComparison.OrdinalIgnoreCase));
        if (BackendOf(buffer) is MatrixAccount)
            return matrixIgnored.GetValueOrDefault(id)?.Contains(member?.Account ?? nick) == true;
        var who = $"{nick}!{member?.Host ?? "*@*"}".ToLowerInvariant();
        return (Config(id)?["ignore"] as JsonArray)?.Any(x => Glob(x?.GetValue<string>()?.ToLowerInvariant() ?? "", who)) == true;
    }

    /// <summary>Ignore or stop ignoring nick where buffer is.</summary>
    public void Ignore(ulong buffer, string nick, bool on)
    {
        if (ConfigIdOf(buffer) is not { } id) return;
        if (BackendOf(buffer) is MatrixAccount m)
        {
            var member = session.Members(buffer).FirstOrDefault(x => x.Nick == nick);
            m.IgnoreUser(buffer, member?.Account ?? nick, on);
            return;
        }
        if (on) SetIgnored(id, $"{nick}!*@*", true);
        else
            foreach (var mask in (Config(id)?["ignore"] as JsonArray)?.Select(x => x?.GetValue<string>() ?? "").ToList() ?? new())
                if (Glob(mask.ToLowerInvariant(), $"{nick}!*@*".ToLowerInvariant()) || mask.StartsWith(nick + "!", StringComparison.OrdinalIgnoreCase))
                    SetIgnored(id, mask, false);
    }

    private static bool Glob(string pattern, string text) =>
        System.Text.RegularExpressions.Regex.IsMatch(text,
            "^" + System.Text.RegularExpressions.Regex.Escape(pattern).Replace("\\*", ".*").Replace("\\?", ".") + "$");

    /// <summary>Signed in, or the tokens renewed: the session from now on, not the password.</summary>
    private void KeepSession(string id, string session)
    {
        EditConfig(id, c => { c["session"] = session; c["password"] = ""; });
    }

    private string NameOf(string id) => Config(id) is { } c ? S(c, "name") : "";

    private void OnMatrix(string id, MatrixEvent e)
    {
        switch (e)
        {
            case MatrixEvent.Session:
                // (kept already, see StartBackend)
                Status?.Invoke(NameOf(id), "", false);
                break;
            case MatrixEvent.OpenUrl o:
                // signing in on the server's own page (OIDC): the browser comes back to the core
                _ = Windows.System.Launcher.LaunchUriAsync(new Uri(o.Url));
                Status?.Invoke(NameOf(id), T("Sign in in your browser"), false);
                break;
            case MatrixEvent.LoginFailed f:
                SignInFailed?.Invoke(id, T("Login failed: {e}").Replace("{e}", f.Message));
                break;
            case MatrixEvent.Failed f when f.Message.Contains("refresh token", StringComparison.OrdinalIgnoreCase):
                // the session cannot be renewed (its token was used up): only signing in again helps
                SignInFailed?.Invoke(id, f.Message);
                break;
            case MatrixEvent.Failed f:
                Status?.Invoke(NameOf(id), f.Message, true);
                break;
            case MatrixEvent.Security sec:
                security[id] = new Security(sec.Recovery, sec.Verified);
                MatrixNews?.Invoke(id, e);
                break;
            case MatrixEvent.RecoveryKey or MatrixEvent.Verification or MatrixEvent.RoomsFound:
                MatrixNews?.Invoke(id, e);
                break;
            case MatrixEvent.Invited inv:
                MatrixNews?.Invoke(id, e);
                break;
            case MatrixEvent.Appears ap:
                if (Cast.SetLook(ap.Nick, ap.Character) is { } got)
                    foreach (var c in comics.Values) c.Relook(ap.Nick, got);
                break;
            case MatrixEvent.Ignored ig:
                matrixIgnored[id] = ig.Users;
                break;
            case MatrixEvent.FileSent fs when fs.Error.Length > 0:
                Status?.Invoke(NameOf(id), T("Sending {name} failed: {e}").Replace("{name}", fs.Name).Replace("{e}", fs.Error), true);
                break;
            case MatrixEvent.Media md:
                GotMedia(md);
                OpenFetched(md);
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
            var compact = Str("joins") == "compact";
            foreach (var line in session.Lines(buffer, MaxLines)) Append(l, line, name, compact, buffer);
            lines[buffer] = l;
        }
        return l;
    }

    /// <summary>A line at the end of a buffer's rows: into the run before it if both fold.</summary>
    private void Append(ObservableCollection<LineItem> list, Line line, string bufferName, bool compact, ulong buffer)
    {
        if (Item(line, bufferName, buffer) is not { } item) return;
        if (compact && LineItem.Folds(line) && list.Count > 0 && LineItem.Folds(list[^1].Line))
            list[^1] = list[^1].With(line, item.AllWords.First());
        else list.Add(item);
    }

    /// <summary>The rows and panels that show url, drawn again (its preview came).</summary>
    public void Redraw(string url)
    {
        foreach (var (b, list) in lines)
            for (int i = 0; i < list.Count; i++)
                if (list[i].Shows(url)) list[i] = list[i].Copy();
        foreach (var c in comics.Values) c.Redraw(url);
    }

    /// <summary>A fold opened or closed.</summary>
    public void Toggle(ulong buffer, LineItem row)
    {
        if (lines.TryGetValue(buffer, out var list) && list.IndexOf(row) is >= 0 and var i) list[i] = row.Toggled();
    }

    private LineItem? Item(Line line, string bufferName, ulong buffer = 0)
    {
        if (line.Kind is LineKind.Join or LineKind.Part or LineKind.Quit or LineKind.Nick && Str("joins") == "hide") return null;
        if (line.Kind == LineKind.Motd && !Bool("show_motd")) return null;
        var w = BalloonCoreMethods.LineWords(line, bufferName, Language);
        return w == null ? null : new LineItem(buffer, line, w);
    }

    /// <summary>The buffer the window shows (its new lines are read already).</summary>
    public ulong? Shown { get; private set; }

    /// <summary>The window is in front: what it shows is being read.</summary>
    public bool Active { get; set; } = true;

    /// <summary>The user looks at buffer.</summary>
    public void Opened(ulong buffer)
    {
        Shown = buffer;
        Buffers.FirstOrDefault(x => x.Id == buffer)?.MarkRead();
        if (ConfigIdOf(buffer) is { } cid)
            Put("last_buffer", new JsonArray(JsonValue.Create(cid), JsonValue.Create(Buffers.FirstOrDefault(x => x.Id == buffer)?.info.Name ?? "")));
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
                    Append(list, l.Line, name, Str("joins") == "compact", l.Buffer);
                    while (list.Count > MaxLines) list.RemoveAt(0);
                }
                if (comics.TryGetValue(l.Buffer, out var cb)) cb.Add(l.Line);
                if (Buffers.FirstOrDefault(x => x.Id == l.Buffer) is { } heard && !l.Line.Own && !l.Line.History
                    && l.Line.Kind is LineKind.Privmsg or LineKind.Action or LineKind.Notice)
                {
                    if (l.Buffer != Shown || !Active) LineHeard?.Invoke(heard, l.Line);
                    if (l.Buffer != Shown) heard.Heard(l.Line.Highlight || heard.IsQuery);
                }
                break;
            case ModelEvent.LineChanged l:
                if (lines.TryGetValue(l.Buffer, out var ll))
                {
                    var i = ll.ToList().FindLastIndex(x => x.Lines.Any(y => y.Id == l.Line.Id));
                    var name = Buffers.FirstOrDefault(b => b.Id == l.Buffer)?.info.Name ?? "";
                    if (i >= 0 && Item(l.Line, name, l.Buffer) is { } item)
                        ll[i] = ll[i].IsFold ? ll[i].Replaced(l.Line, item.AllWords.First()) : item;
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
                MembersChanged?.Invoke(m.Buffer);
                break;
            case ModelEvent.MemberChanged mch:
                MembersChanged?.Invoke(mch.Buffer);
                break;
            case ModelEvent.MemberRemoved mr:
                MembersChanged?.Invoke(mr.Buffer);
                break;
            case ModelEvent.MemberRenamed mrn:
                MembersChanged?.Invoke(mrn.Buffer);
                break;
            case ModelEvent.Typing t:
                Typing?.Invoke(t.Buffer, t.Nicks);
                break;
            case ModelEvent.NetworkChanged n:
                Cast.AddSelfNick(n.Network.Nick);
                foreach (var x in Buffers.Where(x => x.Network == n.Network.Id && x.IsServer))
                    x.Connected = n.Network.Status is NetStatus.Connected;
                NetworkStatus?.Invoke(n.Network.Id);
                break;
            case ModelEvent.Channels ch:
                ChannelsCame?.Invoke(ch.Network, ch.ChannelsValue);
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
        Buffers.Add(item); // (for Key, which looks the buffer up)
        item.Muted = IsMuted(b.Id);
        Buffers.Remove(item);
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
