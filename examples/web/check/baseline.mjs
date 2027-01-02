// The oldest browsers that docs/browser-support.md promises to support, as
// near as Playwright has them: Playwright 1.38's Chromium 117, Firefox 117
// and WebKit 17.0, each a little older than the browser of Baseline 2023
// (Chrome 120, Firefox 121 and Safari 17.2). That Playwright drives them
// (`playwright-core-baseline`), but it can't install them any more: it asks a
// host that is gone, and its unzip hangs on a current Node.
//
// WebKit is only for macOS: Playwright's old WebKit for Linux has no
// OffscreenCanvas, which Safari has had since 16.4. The one for macOS has it
// without WebGL, so a map that draws with WebGL2 in a worker needs another
// browser.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, rename, rm, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import path from "node:path";

const HOST = "https://cdn.playwright.dev/builds";
const BUILDS = {
  "linux-x64": {
    chromium: {
      archive: "chromium/1080/chromium-linux.zip",
      sha256:
        "0dbefaa67c6e72ce091cc2cf63f48b3709b2894981ddc2f88492618d0f84dd2f",
      executable: "chrome-linux/chrome",
    },
    firefox: {
      archive: "firefox/1424/firefox-ubuntu-22.04.zip",
      sha256:
        "08bf507e7527b9c066eb4b47cf587549b1bea98ee86866e3ab6341422373995d",
      executable: "firefox/firefox",
    },
  },
  "darwin-arm64": {
    firefox: {
      archive: "firefox/1424/firefox-mac-13-arm64.zip",
      sha256:
        "ba80e07b5f7e7934b2577a9c42fc7819a0c4334f4c5b3fc0dfac57482598d79e",
      executable: "firefox/Nightly.app/Contents/MacOS/firefox",
    },
    webkit: {
      archive: "webkit/1908/webkit-mac-13-arm64.zip",
      sha256:
        "351aea0828693d5c61fb31899cdbf6aadea9504226afebc1b4720585f73fbf65",
      executable: "pw_run.sh",
    },
  },
};

/**
 * The path of the executable of `browser` (`chromium`, `firefox` or
 * `webkit`), which it downloads into the user's cache the first time.
 */
export async function baselineExecutable(browser) {
  const platform = `${process.platform}-${process.arch}`;
  const build = BUILDS[platform]?.[browser];
  if (!build) throw new Error(`no ${browser} of Baseline 2023 for ${platform}`);
  const cache = path.join(
    process.env.XDG_CACHE_HOME ?? path.join(homedir(), ".cache"),
    "mln-rs/baseline-browsers",
  );
  const installed = path.join(cache, `${browser}-${build.sha256.slice(0, 16)}`);
  if (!existsSync(installed)) {
    const response = await fetch(`${HOST}/${build.archive}`);
    if (!response.ok)
      throw new Error(`${response.url}: HTTP ${response.status}`);
    const archive = Buffer.from(await response.arrayBuffer());
    const sha256 = createHash("sha256").update(archive).digest("hex");
    if (sha256 !== build.sha256)
      throw new Error(`${response.url} has the SHA-256 ${sha256}`);
    // Moved into place whole, so that another run never sees half of it.
    await mkdir(cache, { recursive: true });
    const partial = await mkdtemp(path.join(cache, "partial-"));
    try {
      const zip = path.join(partial, "archive.zip");
      await writeFile(zip, archive);
      execFileSync("unzip", ["-q", zip, "-d", path.join(partial, "browser")]);
      await rename(path.join(partial, "browser"), installed).catch((error) => {
        if (!existsSync(installed)) throw error;
      });
    } finally {
      await rm(partial, { recursive: true, force: true });
    }
  }
  return path.join(installed, build.executable);
}
