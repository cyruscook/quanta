const { spawn } = require("node:child_process");
const { chmodSync, statSync } = require("node:fs");
const { join } = require("node:path");

const server = join(__dirname, "quanta-mcp");
const mode = statSync(server).mode & 0o777;
// Some Claude Desktop versions extract native executables without their execute bit.
if (!(mode & 0o100)) {
  chmodSync(server, mode | 0o100);
}

const child = spawn(server, [], {
  stdio: "inherit",
  env: {
    ...process.env,
    QUANTA_MODEL_PACKS_DIR: join(__dirname, "..", "model-packs"),
    QUANTA_ONNXRUNTIME_LIBRARY: join(__dirname, "..", "runtime", process.argv[2]),
  },
});

child.on("error", (error) => {
  console.error(error.message);
  process.exitCode = 1;
});
child.on("exit", (code) => {
  process.exitCode = code ?? 1;
});
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => child.kill(signal));
}
