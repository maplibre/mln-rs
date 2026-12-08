// The app: a full-screen map, the style that it shows, which opens a picker of
// the styles in examples/styles.json, and the map's status.

import { useState } from "react";
import {
  Modal,
  Pressable,
  SectionList,
  StatusBar,
  StyleSheet,
  Text,
  View,
} from "react-native";
import {
  SafeAreaProvider,
  SafeAreaView,
  useSafeAreaInsets,
} from "react-native-safe-area-context";

import type { Status } from "./MapController";
import { MapView } from "./MapView";
import { defaultStyle, providers, type Style } from "./styles";

export default function App() {
  return (
    <SafeAreaProvider>
      <MapScreen />
    </SafeAreaProvider>
  );
}

function MapScreen() {
  const insets = useSafeAreaInsets();
  const [style, setStyle] = useState(defaultStyle);
  const [picking, setPicking] = useState(false);
  const [status, setStatus] = useState<Status>({ message: "", error: false });
  const theme = style.dark ? dark : light;

  return (
    <View style={styles.root}>
      <StatusBar barStyle={style.dark ? "light-content" : "dark-content"} />
      <MapView mapStyle={style} onStatus={setStatus} />
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={`Style: ${style.name}. Pick another`}
        onPress={() => setPicking(true)}
        style={[styles.styleButton, theme.surface, { top: insets.top + 12 }]}
      >
        <Text style={[styles.styleName, theme.text]}>{style.name}</Text>
        <Text style={[styles.provider, theme.muted]}>{style.provider}</Text>
      </Pressable>
      {status.message === "" ? null : (
        <View
          pointerEvents="none"
          style={[styles.status, theme.surface, { bottom: insets.bottom + 24 }]}
        >
          <Text style={status.error ? styles.error : theme.text}>
            {status.message}
          </Text>
        </View>
      )}
      <StylePicker
        visible={picking}
        current={style}
        onPick={(picked) => {
          setStyle(picked);
          setPicking(false);
        }}
        onClose={() => setPicking(false)}
      />
    </View>
  );
}

interface StylePickerProps {
  readonly visible: boolean;
  readonly current: Style;
  readonly onPick: (style: Style) => void;
  readonly onClose: () => void;
}

/** A sheet of the styles, by provider. */
function StylePicker({ visible, current, onPick, onClose }: StylePickerProps) {
  return (
    <Modal
      visible={visible}
      animationType="slide"
      presentationStyle="pageSheet"
      onRequestClose={onClose}
    >
      <SafeAreaView style={styles.sheet} edges={["top", "bottom"]}>
        <View style={styles.sheetHeader}>
          <Text style={styles.sheetTitle}>Styles</Text>
          <Pressable accessibilityRole="button" onPress={onClose} hitSlop={12}>
            <Text style={styles.done}>Done</Text>
          </Pressable>
        </View>
        <SectionList
          sections={providers}
          keyExtractor={(style) => style.key}
          renderSectionHeader={({ section }) => (
            <Text style={styles.sectionHeader}>{section.title}</Text>
          )}
          renderItem={({ item }) => (
            <Pressable
              accessibilityRole="radio"
              accessibilityState={{ checked: item === current }}
              onPress={() => onPick(item)}
              style={({ pressed }) => [styles.row, pressed && styles.pressed]}
            >
              <Text style={styles.rowText}>{item.name}</Text>
              {item === current ? <Text style={styles.check}>✓</Text> : null}
            </Pressable>
          )}
          stickySectionHeadersEnabled={false}
        />
      </SafeAreaView>
    </Modal>
  );
}

const light = StyleSheet.create({
  surface: { backgroundColor: "rgba(255, 255, 255, 0.94)" },
  text: { color: "#1d2430" },
  muted: { color: "#5b6577" },
});

const dark = StyleSheet.create({
  surface: { backgroundColor: "rgba(24, 27, 33, 0.92)" },
  text: { color: "#e7eaf0" },
  muted: { color: "#9aa3b2" },
});

const styles = StyleSheet.create({
  root: { flex: 1, backgroundColor: "#808080" },
  styleButton: {
    position: "absolute",
    left: 12,
    paddingHorizontal: 14,
    paddingVertical: 8,
    borderRadius: 10,
    shadowColor: "#000",
    shadowOpacity: 0.15,
    shadowRadius: 8,
    shadowOffset: { width: 0, height: 2 },
    elevation: 3,
  },
  styleName: { fontSize: 16, fontWeight: "600" },
  provider: { fontSize: 12 },
  status: {
    position: "absolute",
    alignSelf: "center",
    maxWidth: "90%",
    paddingHorizontal: 14,
    paddingVertical: 8,
    borderRadius: 8,
  },
  error: { color: "#b42318" },
  sheet: { flex: 1, backgroundColor: "#f6f7f9" },
  sheetHeader: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    paddingHorizontal: 20,
    paddingVertical: 14,
  },
  sheetTitle: { fontSize: 20, fontWeight: "700", color: "#1d2430" },
  done: { fontSize: 17, fontWeight: "600", color: "#2563eb" },
  sectionHeader: {
    paddingHorizontal: 20,
    paddingTop: 18,
    paddingBottom: 6,
    fontSize: 13,
    fontWeight: "600",
    color: "#5b6577",
    textTransform: "uppercase",
  },
  row: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    paddingHorizontal: 20,
    paddingVertical: 14,
    backgroundColor: "#ffffff",
  },
  pressed: { backgroundColor: "#e8ebf0" },
  rowText: { fontSize: 16, color: "#1d2430" },
  check: { fontSize: 16, color: "#2563eb", fontWeight: "700" },
});
