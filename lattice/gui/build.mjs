import { build } from "esbuild";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const relative = path => new URL(path, import.meta.url);
const [{ outputFiles, metafile }, template, css, worker, wasm] = await Promise.all([
  build({
    absWorkingDir: fileURLToPath(relative(".")),
    entryPoints: ["app.tsx"],
    bundle: true,
    minify: true,
    write: false,
    metafile: true,
    charset: "utf8",
    target: "es2022",
    define: { "process.env.NODE_ENV": '"production"' },
  }),
  readFile(relative("index.html"), "utf8"),
  readFile(relative("style.css"), "utf8"),
  readFile(relative("worker.js"), "utf8"),
  readFile(relative("../target/wasm32-unknown-unknown/release/lattice.wasm")),
]);

const inline = code => code.replace(/<\/script/gi, "<\\/script");
const packageRoots = new Set();
for (const output of Object.values(metafile.outputs)) {
  for (const [input, contribution] of Object.entries(output.inputs)) {
    if (!contribution.bytesInOutput) continue;
    const root = input.match(/^(.*node_modules\/(?:@[^/]+\/)?[^/]+)\//)?.[1];
    if (root) packageRoots.add(root);
  }
}
const notices = new Map();
for (const root of [...packageRoots].sort()) {
  for (const filename of ["LICENSE", "LICENSE.md", "LICENSE.txt", "license"]) {
    const license = await readFile(relative(`${root}/${filename}`), "utf8").catch(error => {
      if (error.code !== "ENOENT") throw error;
      return null;
    });
    if (!license) continue;
    const text = license.trim();
    const name = root.split("node_modules/").at(-1);
    notices.set(text, [...(notices.get(text) ?? []), name]);
    break;
  }
}
const licenseText = [...notices].map(([license, names]) => `${names.join(", ")}\n\n${license}`).join("\n\n");
const sections = {
  CSS: css,
  WASM: wasm.toString("base64"),
  WORKER: inline(worker),
  APP: inline(outputFiles[0].text),
  LICENSES: inline(licenseText),
};
const page = template.replace(/\/\* LATTICE_(CSS|WASM|WORKER|APP|LICENSES) \*\//g, (_, key) => sections[key]);
await mkdir(relative("dist/"), { recursive: true });
await writeFile(relative("dist/index.html"), page);
