#!/usr/bin/env bash
# Packs a compiled OpenHarmony module into a HAP and signs it for a bundle,
# with the OpenHarmony SDK's app_packing_tool and hap-sign-tool, which
# DevEco Studio's hvigor runs:
#
#     tools/ohos-pack-hap.sh <work> <bundle> <HAP>
#
# <work> holds the module as restool and es2abc leave it: compiled/ (its
# module.json, resources and resources.index), modules.abc and libs/<abi>.
# The HAP is signed with the SDK's signing keys, which any OpenHarmony
# emulator or developer-mode device trusts. The tool writes its intermediate
# files in <work>.
set -euo pipefail

usage="usage: ohos-pack-hap.sh <work> <bundle> <HAP>"
work="$(cd "${1:?$usage}" && pwd)"
bundle=${2:?$usage}
hap=${3:?$usage}
sdk="$(dirname "${MLN_OHOS_NATIVE:?select the target-ohos environment, which names the OpenHarmony SDK}")"
signing="$sdk/toolchains/lib"

# The SDK's Java tools, without the warnings that new JDKs print about the
# libraries that they bundle.
java_tool() {
    java "$@" 2> >(grep -v '^WARNING: ' >&2 || true)
}

# The packing tool empties the directory that it runs in.
rm -rf "$work/pack"
mkdir -p "$work/pack"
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
    -subject "C=CN, O=OpenHarmony, OU=MapLibre, CN=mln-rs" \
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
    -outFile "$hap" \
    -keystoreFile "$keystore" -keystorePwd "$password" -keyPwd "$password" >/dev/null
