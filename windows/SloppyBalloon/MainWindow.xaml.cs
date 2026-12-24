using Microsoft.UI.Xaml;
using uniffi.balloon_core;

namespace SloppyBalloon;

public sealed partial class MainWindow : Window
{
    public MainWindow()
    {
        InitializeComponent();
        ExtendsContentIntoTitleBar = true;
        CoreText.Text = $"Core {BalloonCoreMethods.CoreVersion()}";
    }
}
