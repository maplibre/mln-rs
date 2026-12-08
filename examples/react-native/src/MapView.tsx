// The map: a MapLibreSurfaceView that a MapController draws on, and that
// passes its touches to the map's gesture recognizer.

import { MapLibreSurfaceView } from "@maplibre/native-react-native";
import { useEffect, useState } from "react";
import { StyleSheet } from "react-native";

import { mapGestures } from "./gestures";
import { MapController, type Status } from "./MapController";
import type { Style } from "./styles";

export interface MapViewProps {
  readonly mapStyle: Style;
  readonly onStatus: (status: Status) => void;
}

export function MapView({ mapStyle, onStatus }: MapViewProps) {
  // The view can report its surface before the effect runs, so the
  // controller exists from the first render, and starts in the effect.
  const [controller] = useState(() => new MapController(mapStyle, onStatus));
  const [gestures] = useState(() => mapGestures(() => controller.recognizer));

  useEffect(() => {
    controller.start();
    return () => controller.dispose();
  }, [controller]);

  useEffect(() => {
    controller.setStyle(mapStyle);
  }, [controller, mapStyle]);

  return (
    <MapLibreSurfaceView
      style={StyleSheet.absoluteFill}
      onLayout={(event) => {
        const { width, height } = event.nativeEvent.layout;
        controller.setSize({
          width: Math.max(1, Math.round(width)),
          height: Math.max(1, Math.round(height)),
        });
      }}
      onSurfaceAvailable={(event) =>
        controller.surfaceAvailable(event.nativeEvent.surface)
      }
      onSurfaceLost={(event) =>
        controller.surfaceLost(event.nativeEvent.surface)
      }
      {...gestures}
    />
  );
}
