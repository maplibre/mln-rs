// React Native's autolinking of the module's Android package; iOS's comes
// from the podspec and package.json's codegenConfig.
module.exports = {
  dependency: {
    platforms: {
      android: {
        packageImportPath: "import org.maplibre.mlnjs.MapLibreNativePackage;",
        packageInstance: "new MapLibreNativePackage()",
      },
    },
  },
};
