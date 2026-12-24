using System.Runtime.InteropServices.WindowsRuntime;
using System.Text.RegularExpressions;
using Microsoft.UI.Xaml.Media.Imaging;
using uniffi.balloon_core;
using Windows.Graphics.Imaging;
using Windows.Storage.Streams;

namespace SloppyBalloon.Model;

/// <summary>A picture or a page's card, as fetched.</summary>
internal sealed record Loaded(bool ImageOnly, string Title, string Description, string Site,
    Picture? Picture, byte[]? Encoded);

/// <summary>
/// Pictures and link previews, as the other apps have them: the core fetches them (with size
/// limits), here they are kept, as the core's pictures for comic panels and as images for the
/// text. Linked pictures and page cards are off unless the user turns them on (fetching a link
/// tells its site that you saw it); a Matrix message's own picture comes through the account's
/// own server, so it is always shown.
/// </summary>
internal sealed partial class AppModel
{
    private readonly Dictionary<string, Loaded> previews = new();
    private readonly HashSet<string> previewsAsked = new();

    /// <summary>A preview came (its url): what shows it, drawn again.</summary>
    public event Action<string>? PreviewCame;

    public const string MediaPrefix = "balloon-media:";

    public static string MediaUrl(ulong buffer, string msgid) => $"{MediaPrefix}{buffer}/{msgid}";

    private static (ulong, string)? MediaOf(string url)
    {
        if (!url.StartsWith(MediaPrefix)) return null;
        var rest = url[MediaPrefix.Length..];
        var slash = rest.IndexOf('/');
        return slash > 0 && ulong.TryParse(rest[..slash], out var b) ? (b, rest[(slash + 1)..]) : null;
    }

    /// <summary>A Matrix message with a picture to show: an image, or a video's small picture.</summary>
    public static bool ShowsMedia(Line line) =>
        line.Code == "media" && line.Msgid.Length > 0 && line.Tags.TryGetValue("media", out var m) && m is "image" or "video";

    /// <summary>The preview of url, asked for if it is not there yet (null: none, or not yet).</summary>
    public Loaded? Preview(string url, bool link = false)
    {
        if (previews.TryGetValue(url, out var p)) return p;
        if (!previewsAsked.Add(url)) return null;
        if (MediaOf(url) is var (buffer, msgid))
        {
            if (BackendOf(buffer) is MatrixAccount m) m.FetchMedia(buffer, msgid, true);
        }
        else
            BalloonCoreMethods.FetchPreview(url, link ? PreviewKind.Link : PreviewKind.Image,
                new PreviewEvents((u, pr) => ui.TryEnqueue(() => _ = GotPreview(u, pr))));
        return null;
    }

    /// <summary>Whether a preview is still on its way.</summary>
    public bool PreviewPending(string url) => !previews.ContainsKey(url) && previewsAsked.Contains(url);

    private async Task GotPreview(string url, uniffi.balloon_core.Preview? p)
    {
        Picture? pic = null;
        if (p?.Image is { Length: > 0 } bytes) pic = await Decode(bytes);
        previews[url] = p == null
            ? new Loaded(true, "", "", "", null, null)
            : new Loaded(p.Kind == PreviewKind.Image, p.Title, p.Description, p.Site, pic, p.Image);
        Redraw(url);
    }

    private void GotMedia(MatrixEvent.Media md)
    {
        if (!md.Preview) return;
        var url = MediaUrl(md.Buffer, md.Msgid);
        _ = GotPreview(url, md.Data.Length == 0 ? null
            : new uniffi.balloon_core.Preview(PreviewKind.Image, "", "", "", md.Data));
    }

    /// <summary>The pictures settings changed: the comics anew, with or without them.</summary>
    private void PreviewsChanged() => comics.Clear();

    /// <summary>An image (PNG, JPEG, GIF, WebP...) as the core's picture: RGBA, not
    /// premultiplied, at most 1024 on its longest side.</summary>
    private static async Task<Picture?> Decode(byte[] data)
    {
        try
        {
            using var stream = new InMemoryRandomAccessStream();
            await stream.WriteAsync(data.AsBuffer());
            stream.Seek(0);
            var dec = await BitmapDecoder.CreateAsync(stream);
            var (w, h) = (dec.PixelWidth, dec.PixelHeight);
            var k = Math.Min(1.0, 1024.0 / Math.Max(w, h));
            var t = new BitmapTransform
            {
                ScaledWidth = Math.Max(1, (uint)Math.Round(w * k)),
                ScaledHeight = Math.Max(1, (uint)Math.Round(h * k)),
                InterpolationMode = BitmapInterpolationMode.Fant,
            };
            var px = await dec.GetPixelDataAsync(BitmapPixelFormat.Rgba8, BitmapAlphaMode.Straight, t,
                ExifOrientationMode.RespectExifOrientation, ColorManagementMode.ColorManageToSRgb);
            var rgba = px.DetachPixelData();
            // (turned by its EXIF orientation: the sides may have swapped)
            var (sw, sh) = rgba.Length == t.ScaledWidth * t.ScaledHeight * 4 ? (t.ScaledWidth, t.ScaledHeight) : (t.ScaledHeight, t.ScaledWidth);
            return new Picture(sw, sh, rgba);
        }
        catch (Exception)
        {
            return null;
        }
    }

    /// <summary>An image for the text view, from its file's bytes.</summary>
    public static async Task<BitmapImage?> Image(byte[] data, int width)
    {
        try
        {
            using var stream = new InMemoryRandomAccessStream();
            await stream.WriteAsync(data.AsBuffer());
            stream.Seek(0);
            var img = new BitmapImage { DecodePixelWidth = width };
            await img.SetSourceAsync(stream);
            return img;
        }
        catch (Exception)
        {
            return null;
        }
    }

    private static readonly Regex LinkRe = new(@"https?://[^\s<>""']+[^\s<>""'.,;:!?)\]]", RegexOptions.IgnoreCase);
    private static readonly string[] ImageEnds = { ".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp" };

    /// <summary>The links in text (without IRC's formatting).</summary>
    public static List<string> Links(string text) =>
        LinkRe.Matches(BalloonCoreMethods.Strip(text)).Select(m => m.Value).ToList();

    /// <summary>The image links in text, at most three (as the core's comic finds them).</summary>
    public static List<string> ImageLinks(string text) =>
        Links(text).Where(u => Uri.TryCreate(u, UriKind.Absolute, out var x)
                               && ImageEnds.Any(e => x.AbsolutePath.EndsWith(e, StringComparison.OrdinalIgnoreCase)))
            .Take(3).ToList();

    /// <summary>A Matrix file, fetched whole and opened with the app Windows has for it.</summary>
    public void OpenMedia(string url)
    {
        if (MediaOf(url) is var (buffer, msgid) && BackendOf(buffer) is MatrixAccount m)
        {
            openWanted.Add(url);
            m.FetchMedia(buffer, msgid, false);
        }
    }

    private readonly HashSet<string> openWanted = new();

    private async void OpenFetched(MatrixEvent.Media md)
    {
        var url = MediaUrl(md.Buffer, md.Msgid);
        if (md.Preview || !openWanted.Remove(url) || md.Data.Length == 0) return;
        try
        {
            var name = string.Join("_", (md.Name.Length > 0 ? md.Name : "file").Split(Path.GetInvalidFileNameChars()));
            var dir = Path.Combine(Path.GetTempPath(), "SloppyBalloon");
            Directory.CreateDirectory(dir);
            var path = Path.Combine(dir, name);
            await File.WriteAllBytesAsync(path, md.Data);
            var file = await Windows.Storage.StorageFile.GetFileFromPathAsync(path);
            await Windows.System.Launcher.LaunchFileAsync(file);
        }
        catch (Exception e)
        {
            App.Log(e);
        }
    }

    private sealed class PreviewEvents(Action<string, uniffi.balloon_core.Preview?> on) : PreviewListener
    {
        public void OnPreview(string url, PreviewKind want, uniffi.balloon_core.Preview? preview) => on(url, preview);
    }
}
