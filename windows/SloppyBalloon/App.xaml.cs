using Microsoft.UI.Xaml;
using SloppyBalloon.Model;

namespace SloppyBalloon;

public partial class App : Application
{
    private Window? window;

    public App()
    {
        InitializeComponent();
        // what went wrong, kept where it can be read afterwards
        UnhandledException += (_, e) => Log(e.Exception);
        AppDomain.CurrentDomain.UnhandledException += (_, e) => Log(e.ExceptionObject as Exception);
    }

    internal static void Log(Exception? e)
    {
        try
        {
            File.AppendAllText(Path.Combine(AppModel.DataDir, "errors.log"), $"{DateTime.Now:s} {e}\n\n");
        }
        catch (Exception)
        {
        }
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        try
        {
            Model.Notifier.Start();
            window = new MainWindow();
            window.Closed += (_, _) => Model.Notifier.Stop();
            window.Activate();
        }
        catch (Exception e)
        {
            Log(e);
            throw;
        }
    }
}
