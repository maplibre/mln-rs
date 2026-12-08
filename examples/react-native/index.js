// The app's entry, which registers its root component with React Native.

import { AppRegistry } from "react-native";

import { name } from "./app.json";
import App from "./src/App";

AppRegistry.registerComponent(name, () => App);
