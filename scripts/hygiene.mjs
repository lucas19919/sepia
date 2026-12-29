// Automated anti-swamp hygiene check for Sepia's frontend.
// Run with `npm run hygiene` (in app/) or `node scripts/hygiene.mjs`.
// Checks: (1) max 3 CSS files, (2) zero raw `<button className="...btn...">`, (3) zero unreachable TS/TSX files,
// (4) zero orphaned German i18n keys, (5) zero static inline styles, (6) zero names put in small letters without
// `lower()`, (7) reports oversized monolith files (>800 lines) for ongoing cleanup.

import fs from "node:fs";
import path from "node:path";

const repo = path.resolve(import.meta.dirname, "..");
const src = path.join(repo, "app", "src");

function walk(dir, exts, out = []) {
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) walk(full, exts, out);
    else if (exts.some((e) => ent.name.endsWith(e))) out.push(full);
  }
  return out;
}

let failures = 0;
const fail = (msg) => {
  console.error(`FAIL: ${msg}`);
  failures++;
};

// 1. CSS sprawl gate: only system.css, ui/ui.css, and app.css.
const cssFiles = walk(src, [".css"]).map((f) => path.relative(src, f).replace(/\\/g, "/"));
if (cssFiles.length > 3) fail(`Expected <= 3 CSS files, found ${cssFiles.length}: ${cssFiles.join(", ")}`);

// 2. Raw .btn button gate (must use <Button> from app/src/ui).
const tsxFiles = walk(src, [".tsx"]).filter((f) => !f.includes(`${path.sep}ui${path.sep}`));
const rawBtns = [];
for (const f of tsxFiles) {
  const lines = fs.readFileSync(f, "utf8").split(/\r?\n/);
  lines.forEach((line, i) => {
    if (/<button[^>]*className="[^"]*(?<![a-zA-Z0-9_-])btn(?![a-zA-Z0-9_-])/.test(line)) rawBtns.push(`${path.relative(src, f)}:${i + 1}`);
  });
}
if (rawBtns.length) fail(`Raw <button className="...btn..."> found (use <Button>): ${rawBtns.join(", ")}`);

// 3. Unreachable TS/TSX file gate (BFS from main.tsx).
const visited = new Set();
const entry = path.join(src, "main.tsx");
const queue = [entry];
visited.add(entry);
while (queue.length) {
  const cur = queue.shift();
  const dir = path.dirname(cur);
  const raw = fs.readFileSync(cur, "utf8");
  // Static imports and exports, and the `import("./page")` of a screen that loads only when it's opened.
  for (const m of raw.matchAll(/(?:(?:import|export)\s+(?:[^'"]*?\s+from\s+)?|import\(\s*)['"]([^'"]+)['"]/g)) {
    if (!m[1].startsWith(".")) continue;
    const base = path.resolve(dir, m[1]);
    for (const c of [base, `${base}.ts`, `${base}.tsx`, path.join(base, "index.ts"), path.join(base, "index.tsx")]) {
      if (fs.existsSync(c) && fs.statSync(c).isFile()) {
        if (!visited.has(c)) {
          visited.add(c);
          queue.push(c);
        }
        break;
      }
    }
  }
}
const allCode = walk(src, [".ts", ".tsx"]).filter((f) => !f.endsWith(".test.ts") && !f.endsWith("vite-env.d.ts"));
const deadFiles = allCode.filter((f) => !visited.has(f)).map((f) => path.relative(src, f));
if (deadFiles.length) fail(`Unreachable files in app/src: ${deadFiles.join(", ")}`);

// 4. Orphaned German i18n key check.
let nonI18n = "";
for (const f of allCode) {
  if (!f.includes(`${path.sep}i18n${path.sep}`)) nonI18n += "\n" + fs.readFileSync(f, "utf8");
}
// Connector login labels come from Rust (crates/engine/src/connectors.rs) and are translated via build.ts.
const connectorsRs = path.join(repo, "crates", "engine", "src", "connectors.rs");
if (fs.existsSync(connectorsRs)) nonI18n += "\n" + fs.readFileSync(connectorsRs, "utf8");
const literals = new Set();
for (const m of nonI18n.matchAll(/"((?:[^"\\\n]|\\.)*)"/g)) {
  try {
    literals.add(JSON.parse(`"${m[1]}"`));
  } catch {}
}
for (const m of nonI18n.matchAll(/'((?:[^'\\\n]|\\.)*)'/g)) literals.add(m[1]);
const deDir = path.join(src, "i18n", "de");
const orphans = [];
for (const f of walk(deDir, [".ts"]).filter((p) => !p.endsWith("index.ts"))) {
  for (const line of fs.readFileSync(f, "utf8").split(/\r?\n/)) {
    const m = line.match(/^  (?:"((?:[^"\\]|\\.)*)"|([A-Za-z_][A-Za-z0-9_]*)):\s*"/);
    if (!m) continue;
    const key = m[1] !== undefined ? JSON.parse(`"${m[1]}"`) : m[2];
    if (!literals.has(key)) orphans.push(`${path.basename(f)}: ${key}`);
  }
}
if (orphans.length) fail(`${orphans.length} orphaned German i18n keys (first 10: ${orphans.slice(0, 10).join("; ")})`);

// 5. Static inline style gate. `style={{ ... }}` is only for what a class can't say: a width from state, a colour from
// data. One whose every value is a literal string or number belongs in a class.
const staticStyles = [];
for (const f of walk(src, [".tsx"])) {
  const raw = fs.readFileSync(f, "utf8");
  for (const m of raw.matchAll(/style=\{\{([^}]*)\}\}/g)) {
    // Take away every literal and every property's name: whatever is left is a value worked out at run time.
    const rest = m[1]
      .replace(/"[^"]*"|'[^']*'|`[^`$]*`/g, "")
      .replace(/-?\d+(\.\d+)?/g, "")
      .replace(/[A-Za-z_$][\w$]*\s*:/g, "")
      .replace(/[\s,]/g, "");
    if (!rest) staticStyles.push(`${path.relative(src, f)}:${raw.slice(0, m.index).split("\n").length}`);
  }
}
if (staticStyles.length) fail(`Static inline styles (put them in a class in ui/ui.css): ${staticStyles.join(", ")}`);

// 6. A name put in small letters goes through `lower()`, which leaves German's nouns their capital. An agent's goal is
// written in English whatever the reader's language.
const lowered = [];
for (const f of allCode.filter((p) => !/\.test\.|format\.ts$|AgentNew\.tsx$/.test(p))) {
  const raw = fs.readFileSync(f, "utf8");
  for (const m of raw.matchAll(/\b(?:label|typeLabel|typePlural|groupTitle)\([^()]*(?:\([^()]*\)[^()]*)*\)\.toLowerCase\(\)/g)) {
    lowered.push(`${path.relative(src, f)}:${raw.slice(0, m.index).split("\n").length}`);
  }
}
if (lowered.length) fail(`Names put in small letters by hand (use lower() from format.ts): ${lowered.join(", ")}`);

// 7. Advisory report: remaining monolith TS/TSX files (>800 lines).
const monoliths = allCode
  .map((f) => ({ file: path.relative(src, f).replace(/\\/g, "/"), lines: fs.readFileSync(f, "utf8").split(/\r?\n/).length }))
  .filter((x) => x.lines > 800)
  .sort((a, b) => b.lines - a.lines);
if (!failures) console.log(`Hygiene OK: ${cssFiles.length} CSS files, 0 raw .btn, 0 dead files, 0 orphaned i18n keys, 0 static inline styles.`);
if (monoliths.length) console.log(`Advisory — monolith files >800 lines (${monoliths.length}): ${monoliths.map((m) => `${m.file} (${m.lines})`).join(", ")}`);

process.exit(failures ? 1 : 0);
