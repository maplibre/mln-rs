"""The app: a window that the map fills, a style picker in its header bar, and a
status line over the map while a style loads or after the map fails."""

from __future__ import annotations

import asyncio
import logging
import sys

import gi

gi.require_version("Gdk", "4.0")
gi.require_version("Gtk", "4.0")
gi.require_version("Graphene", "1.0")
gi.require_version("MapLibre", "0")

from gi.events import GLibEventLoopPolicy  # noqa: E402
from gi.repository import Gdk, Gio, GLib, Graphene, Gtk  # noqa: E402

from .map_view import MapView  # noqa: E402
from .styles import Style, load_catalog  # noqa: E402

log = logging.getLogger(__name__)

CSS = """
.map-status {
  margin: 0 20px 48px;
  padding: 8px 14px;
  border-radius: 8px;
  color: #212121;
  background-color: alpha(white, 0.92);
}
.map-status.error {
  color: #a1261c;
  background-color: #fdedeb;
}
"""

# How long a screenshot waits for the map to load.
SCREENSHOT_TIMEOUT_S = 120


class Window(Gtk.ApplicationWindow):
    def __init__(self, app: Application, styles: list[Style], style: Style) -> None:
        super().__init__(
            application=app, title="MapLibre", default_width=1000, default_height=700
        )
        self._styles = styles
        self._closing = False

        self.map_view = MapView(style)
        status = Gtk.Label(
            css_classes=["map-status"],
            halign=Gtk.Align.CENTER,
            valign=Gtk.Align.END,
            wrap=True,
            can_target=False,
            visible=False,
        )
        self.map_view.connect("notify::status", self._on_status, status)
        overlay = Gtk.Overlay(child=self.map_view)
        overlay.add_overlay(status)
        self.set_child(overlay)

        picker = Gtk.DropDown(
            model=Gtk.StringList.new([entry.name for entry in styles]),
            selected=styles.index(style),
            tooltip_text="Style",
            enable_search=True,
            expression=Gtk.PropertyExpression.new(Gtk.StringObject, None, "string"),
        )
        picker.connect("notify::selected", self._on_style_selected)
        header = Gtk.HeaderBar()
        header.pack_start(picker)
        self.set_titlebar(header)
        self.connect("close-request", self._on_close_request)

    def _on_style_selected(self, picker: Gtk.DropDown, _pspec: object) -> None:
        style = self._styles[picker.get_selected()]
        set_dark(style.dark)
        self.get_application().create_asyncio_task(self.map_view.set_style(style))

    def _on_status(self, view: MapView, _pspec: object, label: Gtk.Label) -> None:
        label.set_label(view.props.status)
        label.set_visible(view.props.status != "")
        if view.props.failed:
            label.add_css_class("error")
        else:
            label.remove_css_class("error")

    # The window closes once the map's teardown finishes.
    def _on_close_request(self, _window: Gtk.Window) -> bool:
        if not self._closing:
            self._closing = True
            self.get_application().create_asyncio_task(self._close())
        return True

    async def _close(self) -> None:
        await self.map_view.stop()
        self.destroy()

    async def screenshot(self, path: str) -> None:
        """Saves the window as a PNG once the map loads."""
        await asyncio.wait_for(self.map_view.loaded(), SCREENSHOT_TIMEOUT_S)
        # The frame that shows the map draws first.
        await next_frame(self)
        width, height = self.get_width(), self.get_height()
        # The image has as many pixels as the window has on the display.
        scale = self.get_surface().get_scale()
        snapshot = Gtk.Snapshot()
        snapshot.scale(scale, scale)
        Gtk.WidgetPaintable.new(self).snapshot(snapshot, width, height)
        bounds = Graphene.Rect().init(0, 0, width * scale, height * scale)
        texture = self.get_renderer().render_texture(snapshot.to_node(), bounds)
        texture.save_to_png(path)


class Application(Gtk.Application):
    def __init__(self) -> None:
        super().__init__(
            application_id="org.maplibre.mln_rs.example.gtk",
            flags=Gio.ApplicationFlags.NON_UNIQUE,
        )
        self.add_main_option(
            "style",
            ord("s"),
            GLib.OptionFlags.NONE,
            GLib.OptionArg.STRING,
            "The style to show first, by its key in examples/styles.json",
            "KEY",
        )
        self.add_main_option(
            "screenshot",
            0,
            GLib.OptionFlags.NONE,
            GLib.OptionArg.FILENAME,
            "Save the window as a PNG once the map loads, then quit",
            "PATH",
        )
        self.styles, self.style = load_catalog()
        self.screenshot: str | None = None
        self.exit_status = 0

    def do_handle_local_options(self, options: GLib.VariantDict) -> int:
        if (key := options.lookup_value("style")) is not None:
            matches = [style for style in self.styles if style.key == key.get_string()]
            if not matches:
                print(f"No style has the key {key.get_string()!r}", file=sys.stderr)
                return 2
            self.style = matches[0]
        if (path := options.lookup_value("screenshot")) is not None:
            self.screenshot = path.get_bytestring().decode()
        return -1

    def do_startup(self) -> None:
        Gtk.Application.do_startup(self)
        css = Gtk.CssProvider()
        css.load_from_string(CSS)
        Gtk.StyleContext.add_provider_for_display(
            Gdk.Display.get_default(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )

    def do_activate(self) -> None:
        set_dark(self.style.dark)
        window = Window(self, self.styles, self.style)
        window.present()
        self.create_asyncio_task(self._start(window))

    async def _start(self, window: Window) -> None:
        try:
            await window.map_view.start()
            if self.screenshot is not None:
                await window.screenshot(self.screenshot)
                window.close()
        except (GLib.Error, TimeoutError) as error:
            log.error("the map failed: %s", error)
            self.exit_status = 1
            if self.screenshot is not None:
                window.close()


def set_dark(dark: bool) -> None:
    """Dark styles switch the window into its dark theme."""
    Gtk.Settings.get_default().props.gtk_interface_color_scheme = (
        Gtk.InterfaceColorScheme.DARK if dark else Gtk.InterfaceColorScheme.DEFAULT
    )


async def next_frame(widget: Gtk.Widget) -> None:
    """Waits for the widget's frame clock to tick."""
    tick = asyncio.get_running_loop().create_future()

    def on_tick(_widget: Gtk.Widget, _clock: Gdk.FrameClock) -> bool:
        tick.set_result(None)
        return GLib.SOURCE_REMOVE

    widget.add_tick_callback(on_tick)
    await tick


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")
    # The asyncio event loop of the main context, which the application runs
    # while it runs the main loop.
    GLibEventLoopPolicy().get_event_loop()
    app = Application()
    status = app.run(sys.argv)
    return status or app.exit_status
