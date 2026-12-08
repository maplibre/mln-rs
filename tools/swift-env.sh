# shellcheck shell=bash
# Sourced by the tasks in .config/mise/tasks/swift/ that run the Swift
# toolchain. On Linux, every machine installs the toolchain built for Ubuntu
# 24.04, whose SwiftPM and linkers load libxml2.so.2; Ubuntu from 26.04 on
# ships only libxml2.so.16, so this points the loader at the libxml2 that mise
# installs from conda-forge (.config/mise/config.toml). The path stays out of
# the config's [env] because it holds a whole conda dependency set (ICU,
# libstdc++, libgcc) that only the Swift toolchain should see. macOS builds
# with Xcode's toolchain and has no conda:libxml2, so `mise where` fails there
# and the loader path is left as it is.

if swift_env_libxml2="$(mise where conda:libxml2 2>/dev/null)"; then
    export LD_LIBRARY_PATH="$swift_env_libxml2/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
unset swift_env_libxml2
