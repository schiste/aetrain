import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

process.chdir(fileURLToPath(new URL("../", import.meta.url)));
function report(file, line) {
  console.error(`${file}:${line} unexpected environment access or private configuration marker`);
  process.exitCode = 1;
}
if (process.argv.includes("--dist")) {
  const built = globSync("dist/**/*.{js,mjs,css,html,map,json,svg,txt}");
  if (!built.length) throw new Error("Missing browser build");
  for (const file of built) {
    const source = readFileSync(file, "utf8");
    const marker = /\b(?:TRAFIKLAB_API_KEY|RDM_TIMETABLE_URL|CLOUDFLARE_\w+|R2_(?:SECRET_)?ACCESS_KEY\w*|AWS_\w+|AETRAIN_(?:ENV_FILE|ACCEPT_\w+|MAX_CALENDAR_SERVICE_DAYS)|(?:VITE_|NEXT_PUBLIC_)(?!DATA_BASE_URL\b)\w+)\b/;
    const match = marker.exec(source);
    if (match) report(file, source.slice(0, match.index).split("\n").length);
  }
} else {
  for (const file of globSync("src/**/*.ts")) {
    if (file.startsWith("src/config/") || file.endsWith(".test.ts")) continue;
    const lines = readFileSync(file, "utf8").split("\n");
    lines.forEach((line, i) => {
      if (/^\s*(?:\/\/|\*)/.test(line)) return;
      if (/(?:import\.meta|process)(?:\s+as [^\n]*?\))?\s*\??(?:\.env\b|\[["']env["']\])/.test(line)) report(file, i + 1);
    });
  }
  for (const file of globSync("../../packages/rust/*/src/**/*.rs")) {
    if (file.endsWith("/credentials.rs") || file.endsWith("/main.rs")) continue;
    const lines = readFileSync(file, "utf8").split("\n");
    lines.forEach((line, i) => {
      if (/\benv::var(?:_os)?\(/.test(line) && !line.includes('var_os("UPDATE_GOLDEN")')) report(file, i + 1);
    });
  }
}
