const { spawnSync } = require("node:child_process");

for (const args of [["install"], ["run", "check"]]) {
    const result = spawnSync("npm", args, {
        stdio: "inherit",
        shell: process.platform === "win32",
    });
    if (result.status !== 0) process.exit(result.status ?? 1);
}
