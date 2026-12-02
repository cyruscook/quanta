import {readFile} from "node:fs/promises";
import {WASI} from "node:wasi";

const [, , executable, ...args] = process.argv;
const wasi = new WASI({version: "preview1", args: [executable, ...args]});
const module = await WebAssembly.compile(await readFile(executable));
const instance = await WebAssembly.instantiate(module, wasi.getImportObject());
process.exitCode = wasi.start(instance);
