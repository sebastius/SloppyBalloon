using uniffi.balloon_core;

namespace SloppyBalloon.Model;

/// <summary>A file the user picked, pasted or dropped, to send.</summary>
internal sealed record Picked(string Name, string Mime, byte[] Data);

/// <summary>
/// Sending files, as the other apps do: to a Matrix room through the account's own server;
/// on The Lounge through its uploader when it takes them; otherwise to the file host of the
/// settings, and the link into the message line.
/// </summary>
internal sealed partial class AppModel
{
    /// <summary>Where a file sent in buffer goes, in words, and whether it goes to the room itself.</summary>
    public (string Words, bool Room, bool Encrypted) UploadDestination(ulong buffer) => BackendOf(buffer) switch
    {
        MatrixAccount => ("", true, Buffers.FirstOrDefault(b => b.Id == buffer)?.info.Encrypted == true),
        LoungeAccount a when a.TakesUploads() => (T("your The Lounge server"), false, false),
        _ => (Str("upload_host") == "litterbox" ? "Litterbox" : "catbox.moe", false, false),
    };

    /// <summary>A file sent or uploaded; linked: the link to put in the message line (not for Matrix).</summary>
    public void Send(Picked file, ulong buffer, Action<string> linked)
    {
        var listener = new UploadEvents(r => ui.TryEnqueue(() =>
        {
            if (r is UploadResult.Done d) linked(d.Url);
            else Status?.Invoke(file.Name, T("Sending {name} failed: {e}").Replace("{name}", file.Name).Replace("{e}", UploadError(r)), true);
        }));
        switch (BackendOf(buffer))
        {
            case MatrixAccount m:
                m.SendFile(buffer, file.Name, file.Mime, file.Data);
                break;
            case LoungeAccount a when a.TakesUploads():
                a.Upload(file.Name, file.Mime, file.Data, listener);
                break;
            default:
                var host = Str("upload_host") == "litterbox" ? "litterbox" : "catbox";
                var time = Str("litterbox_time") is { Length: > 0 } t ? t : "24h";
                BalloonCoreMethods.UploadToHost(host, time, file.Name, file.Mime, file.Data, listener);
                break;
        }
    }

    private string UploadError(UploadResult r) => r switch
    {
        UploadResult.NotNow => T("The Lounge does not take uploads right now"),
        UploadResult.TooLarge t => T("The file is larger than The Lounge allows ({mb:.1f} MB)").Replace("{mb:.1f}", (t.Max / 1048576.0).ToString("0.0")),
        UploadResult.NoAnswer => T("The Lounge did not answer"),
        UploadResult.Failed f when f.Message.Length > 0 => f.Message,
        UploadResult.Failed f => f.Status > 0 ? T("the server answered {code}").Replace("{code}", f.Status.ToString()) : T("the server could not be reached"),
        _ => "",
    };

    /// <summary>The type of a file by its name, as uploads name it.</summary>
    public static string MimeOf(string name) => Path.GetExtension(name).ToLowerInvariant() switch
    {
        ".png" => "image/png",
        ".jpg" or ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".heic" => "image/heic",
        ".avif" => "image/avif",
        ".bmp" => "image/bmp",
        ".mp4" => "video/mp4",
        ".webm" => "video/webm",
        ".mov" => "video/quicktime",
        ".mp3" => "audio/mpeg",
        ".ogg" => "audio/ogg",
        ".pdf" => "application/pdf",
        ".txt" or ".log" => "text/plain",
        ".zip" => "application/zip",
        _ => "application/octet-stream",
    };

    private sealed class UploadEvents(Action<UploadResult> on) : UploadListener
    {
        public void OnUpload(UploadResult result) => on(result);
    }
}
