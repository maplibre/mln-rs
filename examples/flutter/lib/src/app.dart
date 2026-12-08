import 'package:flutter/material.dart';

import 'map_controller.dart';
import 'map_view.dart';
import 'styles.dart';

/// The app: the map, with a picker of its style, and its progress or failure
/// over it.
class MapApp extends StatefulWidget {
  const MapApp({super.key});

  @override
  State<MapApp> createState() => _MapAppState();
}

class _MapAppState extends State<MapApp> {
  final _controller = MapController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _controller,
    builder: (context, _) {
      // The controls match the map: dark over a dark style.
      final brightness = switch (_controller.style?.dark) {
        true => Brightness.dark,
        false => Brightness.light,
        null => MediaQuery.platformBrightnessOf(context),
      };
      return MaterialApp(
        title: 'MapLibre Native',
        debugShowCheckedModeBanner: false,
        theme: ThemeData(
          colorSchemeSeed: const Color(0xff295daa),
          brightness: brightness,
        ),
        home: Scaffold(
          body: Stack(
            children: [
              Positioned.fill(child: MapView(controller: _controller)),
              if (_controller.catalog case final catalog?)
                Positioned(
                  top: 0,
                  left: 0,
                  child: SafeArea(
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: _StylePicker(
                        catalog: catalog,
                        selected: _controller.style,
                        onSelected: _controller.select,
                      ),
                    ),
                  ),
                ),
              Positioned(
                left: 0,
                right: 0,
                bottom: 0,
                child: SafeArea(
                  child: Padding(
                    padding: const EdgeInsets.all(24),
                    child: Center(child: _StatusBanner(_controller.status)),
                  ),
                ),
              ),
            ],
          ),
        ),
      );
    },
  );
}

/// A button that names [selected], and opens a menu of the catalog's styles.
class _StylePicker extends StatelessWidget {
  const _StylePicker({
    required this.catalog,
    required this.selected,
    required this.onSelected,
  });

  final StyleCatalog catalog;
  final MapStyle? selected;
  final ValueChanged<MapStyle> onSelected;

  @override
  Widget build(BuildContext context) => MenuAnchor(
    menuChildren: [
      for (final style in catalog.styles)
        MenuItemButton(
          onPressed: () => onSelected(style),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                style.name,
                style: style == selected
                    ? const TextStyle(fontWeight: FontWeight.bold)
                    : null,
              ),
              Text(
                style.provider,
                style: Theme.of(context).textTheme.labelSmall,
              ),
            ],
          ),
        ),
    ],
    builder: (context, menu, _) => FilledButton.tonalIcon(
      onPressed: () => menu.isOpen ? menu.close() : menu.open(),
      icon: const Icon(Icons.layers),
      label: Text(selected?.name ?? 'Style'),
    ),
  );
}

/// The map's progress or failure, and nothing once it's ready.
class _StatusBanner extends StatelessWidget {
  const _StatusBanner(this.status);

  final MapStatus status;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final (message, failed) = switch (status) {
      MapLoading(:final message) => (message, false),
      MapFailed(:final message) => (message, true),
      MapReady() => (null, false),
    };
    if (message == null) return const SizedBox.shrink();
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 480),
      child: Material(
        elevation: 2,
        borderRadius: BorderRadius.circular(12),
        color: failed ? colors.errorContainer : colors.surfaceContainerHigh,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
          child: Text(
            message,
            style: TextStyle(
              color: failed ? colors.onErrorContainer : colors.onSurface,
            ),
          ),
        ),
      ),
    );
  }
}
