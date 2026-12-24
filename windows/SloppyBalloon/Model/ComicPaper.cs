using Microsoft.UI;
using uniffi.balloon_core;

namespace SloppyBalloon.Model;

/// <summary>
/// The comic's paper, as the other apps have it (app/src/theme.rs): paper, ink and name tags,
/// the page around the panels, and the same for a dark comic.
/// </summary>
internal sealed record ComicPaper(
    string Key, string Name,
    double[] Paper, double[] Ink, double[] Tag, double[] PageLight, double[] PageDark,
    double[] DarkPaper, double[] DarkInk, double[] DarkTag)
{
    public static readonly ComicPaper[] All =
    {
        new("classic", "Classic (white paper)",
            new[] { 1.0, 1.0, 1.0 }, new[] { 0.0, 0.0, 0.0 }, new[] { 0.35, 0.35, 0.35 },
            new[] { 0.92, 0.92, 0.92 }, new[] { 0.14, 0.14, 0.15 },
            new[] { 0.13, 0.13, 0.14 }, new[] { 0.87, 0.87, 0.85 }, new[] { 0.62, 0.62, 0.62 }),
        new("newsprint", "Newsprint",
            new[] { 0.96, 0.95, 0.91 }, new[] { 0.13, 0.12, 0.11 }, new[] { 0.4, 0.38, 0.35 },
            new[] { 0.85, 0.84, 0.8 }, new[] { 0.16, 0.15, 0.14 },
            new[] { 0.15, 0.14, 0.13 }, new[] { 0.88, 0.86, 0.8 }, new[] { 0.62, 0.6, 0.56 }),
        new("sepia", "Sepia",
            new[] { 0.99, 0.95, 0.85 }, new[] { 0.2, 0.13, 0.07 }, new[] { 0.45, 0.33, 0.2 },
            new[] { 0.89, 0.83, 0.71 }, new[] { 0.18, 0.15, 0.11 },
            new[] { 0.17, 0.13, 0.09 }, new[] { 0.93, 0.84, 0.68 }, new[] { 0.68, 0.56, 0.42 }),
        new("blueprint", "Cool blue",
            new[] { 0.95, 0.97, 1.0 }, new[] { 0.05, 0.1, 0.25 }, new[] { 0.2, 0.3, 0.5 },
            new[] { 0.82, 0.87, 0.95 }, new[] { 0.1, 0.13, 0.2 },
            new[] { 0.08, 0.11, 0.18 }, new[] { 0.84, 0.89, 0.98 }, new[] { 0.55, 0.64, 0.8 }),
    };

    public static ComicPaper Named(string key) => All.FirstOrDefault(p => p.Key == key) ?? All[0];

    public ComicTheme Theme(bool dark) =>
        dark ? new ComicTheme(DarkInk, DarkPaper, DarkTag, true) : new ComicTheme(Ink, Paper, Tag, false);

    public Windows.UI.Color Page(bool dark) => Color(dark ? PageDark : PageLight);

    private static Windows.UI.Color Color(double[] c) =>
        ColorHelper.FromArgb(255, (byte)(c[0] * 255), (byte)(c[1] * 255), (byte)(c[2] * 255));
}
