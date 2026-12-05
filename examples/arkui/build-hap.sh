#!/usr/bin/env bash
# Builds and signs the example's HAP for one ABI, over the TypeScript
# binding's HAR, with the OpenHarmony SDK's own tools, which DevEco Studio's
# hvigor runs:
#
#     examples/arkui/build-hap.sh <abi> <HAR>
#
# The HAP is examples/arkui/build/<abi>/entry.hap. The SDK's CMake builds the
# app's native module (entry/src/main/cpp) with its toolchain file;
# ets-loader compiles the pages and the ability with the SDK's webpack
# configuration, its ArkTS linter's errors failing the build; es2abc merges
# them and the binding's module into modules.abc; restool compiles the
# resources, with examples/styles.json as the raw file styles.json;
# app_packing_tool packs the HAP, and hap-sign-tool signs it with the SDK's
# signing keys.
set -euo pipefail

usage="usage: build-hap.sh <abi> <HAR>"
abi=${1:?$usage}
har="$(cd "$(dirname "${2:?$usage}")" && pwd)/$(basename "$2")"
example="$(cd "$(dirname "$0")" && pwd)"
sdk="$(dirname "${MLN_OHOS_NATIVE:?select the target-ohos environment, which names the OpenHarmony SDK}")"
loader="$sdk/ets/build-tools/ets-loader"
case "$(uname -s)" in
Darwin) ark=build-mac ;;
*) ark=build ;;
esac
es2abc="$loader/bin/ark/$ark/bin/es2abc"
tools="$sdk/toolchains"
signing="$tools/lib"

work="$example/build/$abi"
entry="$work/entry"
module="$entry/src/main"
rm -rf "$work"
mkdir -p "$work/libs/$abi" "$work/cache" "$work/compiled" "$work/pack"
cp -R "$example/entry" "$entry"

# The HAR in oh_modules, where ohpm installs it and ets-loader resolves it,
# and its native module beside the app's.
package="$entry/oh_modules/@maplibre/native"
mkdir -p "$package"
tar -xzf "$har" -C "$package" --strip-components 1
if [[ ! -f "$package/libs/$abi/libmln_js.so" ]]; then
    echo "error: the HAR has no $abi library" >&2
    exit 1
fi
cp "$package/libs/$abi/libmln_js.so" "$work/libs/$abi/"

# The app requires and targets the API level that the HAR declares.
api=$(sed -n 's/^ *compatibleSdkVersion: *\([0-9]*\).*/\1/p' "$package/oh-package.json5")
jq --argjson api "$api" '.app.minAPIVersion = $api | .app.targetAPIVersion = $api' \
    "$example/entry/src/main/module.json" >"$module/module.json"
bundle=$(jq -er .app.bundleName "$module/module.json")
mkdir -p "$module/resources/rawfile"
cp "$example/../styles.json" "$module/resources/rawfile/styles.json"

# The app's native module, whose declarations go in oh_modules, as ohpm
# installs a native module's types.
cmake="$MLN_OHOS_NATIVE/build-tools/cmake/bin"
"$cmake/cmake" -S "$example/entry/src/main/cpp" -B "$work/cpp" -G Ninja \
    -DCMAKE_MAKE_PROGRAM="$cmake/ninja" \
    -DCMAKE_TOOLCHAIN_FILE="$MLN_OHOS_NATIVE/build/cmake/ohos.toolchain.cmake" \
    -DOHOS_ARCH="$abi" -DCMAKE_BUILD_TYPE=Release >/dev/null
"$cmake/cmake" --build "$work/cpp" >/dev/null
cp "$work/cpp/libohos_window.so" "$work/libs/$abi/"
mkdir -p "$entry/oh_modules/libohos_window.so"
cp "$example/entry/src/main/cpp/types/libohos_window/"* "$entry/oh_modules/libohos_window.so/"

# ets-loader reads the project from the environment and a build file, and
# compiles the pages and the ability into records named
# <bundle>/entry/ets/<path>. It leaves the HAR's module external, and imports
# it by the record that harNameOhmMap names.
main=$(sed -n 's/^ *main: *"\(.*\)".*/\1/p' "$package/oh-package.json5")
record="$bundle/entry/oh_modules/@maplibre/native/${main%.*}"
jq -n --arg work "$work" --arg record "$record" '{
  compileMode: "esmodule",
  packageManagerType: "ohpm",
  projectRootPath: $work,
  modulePathMap: { entry: ($work + "/entry") },
  nodeModulesPath: ($work + "/cache/oh_modules"),
  harNameOhmMap: { "@maplibre/native": ("@bundle:" + $record) },
  moduleName: "entry"
}' >"$work/build.json"
(
    # The configuration resolves its loaders from its own directory.
    cd "$loader"
    aceModuleRoot="$module/ets" aceModuleBuild="$work/ets" \
        aceModuleJsonPath="$module/module.json" \
        aceProfilePath="$module/resources/base/profile" \
        aceBuildJson="$work/build.json" cachePath="$work/cache" \
        node "$loader/node_modules/webpack/bin/webpack.js" \
        --config "$example/webpack.config.cjs" \
        --env compatibleSdkVersion="$api" --env buildMode=debug \
        --env compilerType=ark --env sourceMap=none
)
if [[ ! -s "$work/cache/filesInfo.txt" ]]; then
    echo "error: ets-loader didn't compile the pages" >&2
    exit 1
fi

# The HAR's module is one ES module. It and the pages name a native module by
# its library's name, whose record is @app:<bundle>/entry/<name>, which
# ets-loader leaves to the build.
source="$work/cache/maplibre-native.js"
cp "$package/$main" "$source"
cp "$work/cache/filesInfo.txt" "$work/records.txt"
printf '%s;%s;esm;%s;entry\n' "$source" "$record" \
    "entry/oh_modules/@maplibre/native/$main" >>"$work/records.txt"
cut -d';' -f1 "$work/records.txt" | while IFS= read -r file; do
    BUNDLE="$bundle/entry" perl -pi -e 's#(["\x27])lib(\w+)\.so(["\x27])#$1\@app:$ENV{BUNDLE}/$2$3#g' "$file"
done
"$es2abc" --merge-abc --module --output "$work/modules.abc" "@$work/records.txt"

# The SDK's Java tools, without the warnings that new JDKs print about the
# libraries that they bundle.
java_tool() {
    java "$@" 2> >(grep -v '^WARNING: ' >&2 || true)
}

"$tools/restool" -i "$module" -o "$work/compiled" -p "$bundle" \
    -r "$work/compiled/ResourceTable.h" -f >/dev/null
# The packing tool empties the directory that it runs in.
(
    cd "$work/pack"
    java_tool -jar "$signing/app_packing_tool.jar" --mode hap --force true \
        --json-path "$work/compiled/module.json" \
        --ets-path "$work/modules.abc" \
        --lib-path "$work/libs" \
        --resources-path "$work/compiled/resources" \
        --index-path "$work/compiled/resources.index" \
        --out-path "$work/unsigned.hap" >/dev/null
)

# The SDK has signing keys and an unsigned profile template, but no
# application certificate: its application CA issues one for the release
# key, the template becomes the bundle's profile, and the profile key signs
# it.
password=123456
keystore="$signing/OpenHarmony.p12"
for alias in root:"openharmony application root ca" sub:"openharmony application ca"; do
    keytool -exportcert -rfc -alias "${alias#*:}" -keystore "$keystore" \
        -storetype PKCS12 -storepass "$password" >"$work/${alias%%:*}-ca.cer"
done
sign=(java_tool -jar "$signing/hap-sign-tool.jar")
"${sign[@]}" generate-app-cert -keyAlias "openharmony application release" \
    -issuer "C=CN, O=OpenHarmony, OU=OpenHarmony Team, CN=OpenHarmony Application CA" \
    -issuerKeyAlias "openharmony application ca" \
    -subject "C=CN, O=OpenHarmony, OU=MapLibre, CN=mln-rs examples" \
    -signAlg SHA256withECDSA -keystoreFile "$keystore" -keystorePwd "$password" \
    -keyPwd "$password" -issuerKeyPwd "$password" -outForm certChain \
    -rootCaCertFile "$work/root-ca.cer" -subCaCertFile "$work/sub-ca.cer" \
    -outFile "$work/app.cer" >/dev/null
python3 - "$signing/UnsgnedReleasedProfileTemplate.json" "$work/profile.json" \
    "$bundle" "$work/app.cer" <<'PYTHON'
import json, sys

template, target, bundle, chain = sys.argv[1:]
with open(template) as source:
    profile = json.load(source)
with open(chain) as source:
    certificates = source.read()
marker = "-----BEGIN CERTIFICATE-----"
profile["bundle-info"]["bundle-name"] = bundle
profile["bundle-info"]["distribution-certificate"] = certificates[: certificates.index(marker, len(marker))]
# The template's validity ended in 2023.
profile["validity"] = {"not-before": 1600000000, "not-after": 2500000000}
with open(target, "w") as out:
    json.dump(profile, out)
PYTHON
"${sign[@]}" sign-profile -keyAlias "openharmony application profile release" \
    -signAlg SHA256withECDSA -mode localSign \
    -profileCertFile "$signing/OpenHarmonyProfileRelease.pem" \
    -inFile "$work/profile.json" -outFile "$work/profile.p7b" \
    -keystoreFile "$keystore" -keystorePwd "$password" -keyPwd "$password" >/dev/null
"${sign[@]}" sign-app -keyAlias "openharmony application release" \
    -signAlg SHA256withECDSA -mode localSign -appCertFile "$work/app.cer" \
    -profileFile "$work/profile.p7b" -inFile "$work/unsigned.hap" \
    -outFile "$work/entry.hap" \
    -keystoreFile "$keystore" -keystorePwd "$password" -keyPwd "$password" >/dev/null
echo "$work/entry.hap"
