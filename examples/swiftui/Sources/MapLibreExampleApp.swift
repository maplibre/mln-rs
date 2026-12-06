import SwiftUI

@main
struct MapLibreExampleApp: App {
  var body: some Scene {
    WindowGroup {
      switch Result(catching: StyleCatalog.bundled) {
      case .success(let catalog):
        ContentView(catalog: catalog)
      case .failure(let error):
        Text("The style catalog didn't load: \(String(describing: error))")
          .padding()
      }
    }
    .defaultSize(width: 1000, height: 700)
  }
}

/// A map that fills the window, a style picker over it, and a status line
/// while the style loads or after the map fails.
struct ContentView: View {
  @State private var controller: MapController
  @Environment(\.scenePhase) private var scenePhase

  init(catalog: StyleCatalog) {
    _controller = State(initialValue: MapController(catalog: catalog))
  }

  var body: some View {
    MapSurface(controller: controller)
      .ignoresSafeArea()
      .overlay(alignment: .topTrailing) {
        StylePicker(catalog: controller.catalog, style: $controller.style)
          .padding()
      }
      .overlay(alignment: .bottom) {
        StatusLine(status: controller.status)
          .padding(.bottom, 48)
      }
      .background(Color(red: 0.95, green: 0.94, blue: 0.91))
      .environment(\.colorScheme, controller.style.isDark ? .dark : .light)
      .onAppear { controller.start() }
      .onDisappear { controller.stop() }
      .onChange(of: scenePhase, initial: true) { _, phase in
        // The window can't show the map in the background, and iOS doesn't
        // let a background app render.
        controller.setVisible(phase != .background)
      }
  }
}

/// A menu of the catalog's styles, by provider.
struct StylePicker: View {
  let catalog: StyleCatalog
  @Binding var style: MapStyle

  var body: some View {
    Menu {
      Picker("Style", selection: $style) {
        ForEach(providers, id: \.self) { provider in
          Section(provider) {
            ForEach(catalog.styles.filter { $0.provider == provider }) { style in
              Text(style.name).tag(style)
            }
          }
        }
      }
      .pickerStyle(.inline)
    } label: {
      Label(style.name, systemImage: "map")
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(.regularMaterial, in: .capsule)
    }
    .buttonStyle(.plain)
    .fixedSize()
  }

  /// The providers, in the catalog's order.
  private var providers: [String] {
    catalog.styles.reduce(into: []) { providers, style in
      if !providers.contains(style.provider) { providers.append(style.provider) }
    }
  }
}

struct StatusLine: View {
  let status: MapStatus

  var body: some View {
    switch status {
    case .loaded:
      EmptyView()
    case .loading:
      label("Loading the style…", error: false)
    case .failed(let message):
      label(message, error: true)
    }
  }

  private func label(_ text: String, error: Bool) -> some View {
    Text(text)
      .font(.callout)
      .foregroundStyle(error ? Color.red : Color.primary)
      .padding(.horizontal, 14)
      .padding(.vertical, 8)
      .background(.regularMaterial, in: .rect(cornerRadius: 8))
      .padding(.horizontal, 20)
      .allowsHitTesting(false)
  }
}
