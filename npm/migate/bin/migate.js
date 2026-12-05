#!/usr/bin/env node
// Runs the migate binary from the platform package npm installed (an optionalDependency matching this os and cpu).
// No install script: it works with --ignore-scripts. The exit code is migate's own: 0 clean, 2 errors, 3 not checked.
"use strict";
const { spawnSync } = require("node:child_process");

const platforms = {
  "darwin arm64": "migate-darwin-arm64",
  "darwin x64": "migate-darwin-x64",
  "linux arm64": "migate-linux-arm64",
  "linux x64": "migate-linux-x64",
};
const name = platforms[`${process.platform} ${process.arch}`];
if (!name) {
  console.error(`migate: no build for ${process.platform} ${process.arch} (macOS and Linux, x64 and arm64)`);
  process.exit(3);
}
let binary;
try {
  binary = require.resolve(`${name}/bin/migate`);
} catch {
  console.error(
    `migate: the package ${name} is not installed. It is an optional dependency of migate: install without ` +
      "--no-optional (or --omit=optional), or install it directly",
  );
  process.exit(3);
}
const run = spawnSync(binary, process.argv.slice(2), { stdio: "inherit" });
if (run.error) {
  console.error(`migate: cannot run ${binary}: ${run.error.message}`);
  process.exit(3);
}
process.exit(run.signal ? 3 : run.status);
