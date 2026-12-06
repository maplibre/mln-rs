// Wraps ets-loader's webpack configuration, which build-hap.sh runs from
// ets-loader's directory, and gives it the app's API level as
// --env compatibleSdkVersion=<api>.
//
// ets-loader runs the ArkTS linter in its standard mode, whose findings are
// errors that fail the build, only for a project whose compatibleSdkVersion
// is 10 or later. hvigor sets it on the project; the webpack configuration
// reads it from neither the build file nor the environment.

const path = require("node:path");

const loader = process.cwd();
const { projectConfig } = require(path.join(loader, "main.js"));
const config = require(path.join(loader, "webpack.config.js"));

module.exports = (env, argv) => {
  projectConfig.compatibleSdkVersion = Number(env.compatibleSdkVersion);
  return config(env, argv);
};
