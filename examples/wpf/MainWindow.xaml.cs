using System.ComponentModel;
using System.Diagnostics.CodeAnalysis;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace MapLibre.Examples.Wpf;

/// <summary>A window that the map fills, with a style picker above it and its status below.</summary>
[SuppressMessage("Design", "CA1001", Justification = "The window disposes the controller as it closes.")]
public partial class MainWindow : Window
{
    private readonly MapController controller;
    private bool closing;
    private bool closed;

    public MainWindow()
    {
        InitializeComponent();
        var catalog = StyleCatalog.Load(Path.Combine(AppContext.BaseDirectory, "styles.json"));
        controller = new MapController(Dispatcher, catalog.Default);
        controller.StatusChanged += ShowStatus;
        Map.Controller = controller;
        Styles.ItemsSource = catalog.Styles;
        Styles.SelectedItem = catalog.Default;
    }

    // The map starts once the window knows its display's scale.
    protected override void OnSourceInitialized(EventArgs e)
    {
        base.OnSourceInitialized(e);
        controller.Start(VisualTreeHelper.GetDpi(this).DpiScaleX);
    }

    // Per-monitor DPI resizes the window's pixels as it moves to a display of another scale.
    protected override void OnDpiChanged(DpiScale oldDpi, DpiScale newDpi)
    {
        base.OnDpiChanged(oldDpi, newDpi);
        controller.ScaleChanged(newDpi.DpiScaleX);
    }

    // The session presents to the map's window, which goes when this one does, so closing waits
    // for the map to release the session first.
    protected override async void OnClosing(CancelEventArgs e)
    {
        base.OnClosing(e);
        if (closed)
        {
            return;
        }

        e.Cancel = true;
        if (closing)
        {
            return;
        }

        closing = true;
        await controller.DisposeAsync();
        closed = true;
        Close();
    }

    private void OnStyleSelected(object sender, SelectionChangedEventArgs e)
    {
        if (Styles.SelectedItem is MapStyle style)
        {
            controller.SetStyle(style);
        }
    }

    private void ShowStatus(Status status)
    {
        StatusText.Text = status.Message;
        StatusText.Foreground = status.Error ? Brushes.DarkRed : SystemColors.ControlTextBrush;
        StatusBar.Visibility = status.Message.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
    }
}
