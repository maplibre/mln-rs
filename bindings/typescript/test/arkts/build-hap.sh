#!/usr/bin/env bash
# Builds and signs the ArkTS test HAP from its staged modules and libraries,
# with the OpenHarmony SDK's own tools, which DevEco Studio's hvigor runs:
#
#     test/arkts/build-hap.sh <work> <bundle>
#
# <work>/ets holds the ES modules (the suite's runner and ability, and
# hypium's), and <work>/libs/<abi> the native libraries. es2abc compiles the
# modules into one modules.abc, restool the resources, and
# tools/ohos-pack-hap.sh packs them into a HAP and signs it for the bundle
# <bundle>. The HAP is <work>/entry_test.hap.
set -euo pipefail

usage="usage: build-hap.sh <work> <bundle>"
work="$(cd "${1:?$usage}" && pwd)"
bundle=${2:?$usage}
module=entry_test
sdk="$(dirname "${MLN_OHOS_NATIVE:?select the target-ohos environment, which names the OpenHarmony SDK}")"
api=$(jq -er .apiVersion "$sdk/ets/oh-uni-package.json")
case "$(uname -s)" in
Darwin) ark=build-mac ;;
*) ark=build ;;
esac
es2abc="$sdk/ets/build-tools/ets-loader/bin/ark/$ark/bin/es2abc"
tools="$sdk/toolchains"

# A module names a system module as @ohos.x and a packed library by its
# file's name; their records are @ohos:x and @app:<bundle>/<module>/<name>,
# and a relative import names its record without an extension.
records="$work/records.txt"
: >"$records"
while IFS= read -r -d '' source; do
    relative=${source#"$work"/}
    BUNDLE="$bundle/$module" perl -pi -e '
        s#(["\x27])\@ohos\.#$1\@ohos:#g;
        s#(["\x27])lib(\w+)\.so(["\x27])#$1\@app:$ENV{BUNDLE}/$2$3#g;
        s#(["\x27])(\.\.?/[^"\x27]*)\.(?:ts|js|mjs)(["\x27])#$1$2$3#g;
    ' "$source"
    printf '%s;%s;esm;%s;%s\n' "$source" "$bundle/$module/${relative%.*}" \
        "$module/$relative" "$module" >>"$records"
done < <(find "$work/ets" -type f -name '*.js' -print0)
"$es2abc" --merge-abc --module --extension=js --output "$work/modules.abc" "@$records"

# The module: its manifest, which names the ability that the runner starts
# beside, and the resources that the manifest names.
rm -rf "$work/module" "$work/compiled"
mkdir -p "$work/module/resources/base/element" "$work/module/resources/base/media" \
    "$work/compiled"
cat >"$work/module/module.json" <<JSON
{
  "app": {
    "bundleName": "$bundle",
    "vendor": "maplibre",
    "versionCode": 1,
    "versionName": "1.0.0",
    "minAPIVersion": $api,
    "targetAPIVersion": $api,
    "apiReleaseType": "Release",
    "debug": true,
    "bundleType": "app",
    "icon": "\$media:icon",
    "label": "\$string:label"
  },
  "module": {
    "name": "$module",
    "type": "entry",
    "description": "\$string:label",
    "mainElement": "TestAbility",
    "deviceTypes": ["default"],
    "deliveryWithInstall": true,
    "installationFree": false,
    "virtualMachine": "ark",
    "compileMode": "esmodule",
    "abilities": [
      {
        "name": "TestAbility",
        "srcEntry": "./ets/TestAbility.ts",
        "exported": true,
        "icon": "\$media:icon",
        "label": "\$string:label",
        "startWindowIcon": "\$media:icon",
        "startWindowBackground": "\$color:background"
      }
    ]
  }
}
JSON
printf '{"string":[{"name":"label","value":"mln-js tests"}]}\n' \
    >"$work/module/resources/base/element/string.json"
printf '{"color":[{"name":"background","value":"#FFFFFF"}]}\n' \
    >"$work/module/resources/base/element/color.json"
# A one-pixel icon.
python3 - "$work/module/resources/base/media/icon.png" <<'PYTHON'
import struct, sys, zlib

def chunk(kind, data):
    body = kind + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 6, 0, 0, 0))
png += chunk(b"IDAT", zlib.compress(b"\x00\x00\x00\x00\xff")) + chunk(b"IEND", b"")
with open(sys.argv[1], "wb") as out:
    out.write(png)
PYTHON
"$tools/restool" -i "$work/module" -o "$work/compiled" -p "$bundle" \
    -r "$work/compiled/ResourceTable.h" -f >/dev/null
"$(dirname "$0")/../../../../tools/ohos-pack-hap.sh" "$work" "$bundle" "$work/$module.hap"
