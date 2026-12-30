#!/usr/bin/env node
/**
 * Writes the numbers the public page shows into `src/data/stats.json`, so no
 * count is typed by hand.
 *
 * Sources, all from the repository (no network, no test run — the counts are
 * static facts about the source tree):
 *   - version        Cargo.toml
 *   - tests          `#[test]` functions in tests/*.rs
 *   - memoryTypes    MemoryType variants in src/model.rs
 *   - mcpTools       #[tool(name = "…")] in src/mcp.rs
 *   - httpRoutes     .route("…") in src/http.rs
 *   - cliCommands    subcommand variants in src/main.rs
 *   - modules        src/*.rs (excluding lib.rs and main.rs)
 */
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const webRoot = resolve(import.meta.dirname, "..");
const root = resolve(webRoot, "..");
const outFile = join(webRoot, "src/data/stats.json");

/*
 * Vercel builds the `site/` directory as an isolated project, while local
 * development runs from the complete Rust repository. Use the live source tree
 * when it is present; otherwise preserve the committed, release-verified stats
 * that were generated before deployment.
 */
const hasRustSource = (rel) => {
  try {
    readFileSync(join(root, rel));
    return true;
  } catch {
    return false;
  }
};

if (!hasRustSource("Cargo.toml")) {
  const committed = readFileSync(outFile, "utf8");
  console.log("gen-stats: isolated site build; using committed stats", committed.trim());
} else {
  const read = (rel) => readFileSync(join(root, rel), "utf8");

  const cargo = read("Cargo.toml");
  const versionMatch = cargo.match(/^version = "([^"]+)"/m);
  const versionLabel = versionMatch ? versionMatch[1] : "0.0.0";
  const version = parseInt(versionLabel.split(".")[0] ?? "0", 10) || 0;

  let tests = 0;
  for (const file of readdirSync(join(root, "tests"))) {
    if (!file.endsWith(".rs")) continue;
    const src = readFileSync(join(root, "tests", file), "utf8");
    tests += (src.match(/^\s*#\[(?:tokio::)?test\]/gm) || []).length;
  }

  const model = read("src/model.rs");
  const typeBlock = model.match(/pub enum MemoryType \{([\s\S]*?)\n\}/);
  const memoryTypes = typeBlock
    ? (typeBlock[1].match(/^\s{4}[A-Z][A-Za-z0-9]*,/gm) || []).length
    : 0;
  const mcpTools = (read("src/mcp.rs").match(/#\[tool\(/g) || []).length;
  const httpRoutes = (read("src/http.rs").match(/\.route\("/g) || []).length;
  const main = read("src/main.rs");
  const commandBlock = main.match(/enum Command \{([\s\S]*?)\n\}/);
  const cliCommands = commandBlock
    ? (commandBlock[1].match(/^\s{4}[A-Z][A-Za-z0-9]*(?: \{|,)/gm) || []).length
    : 0;
  const modules = readdirSync(join(root, "src")).filter((f) => f.endsWith(".rs")).length;

  const stats = {
    version,
    versionLabel,
    tests,
    memoryTypes,
    mcpTools,
    httpRoutes,
    cliCommands,
    modules,
  };

  writeFileSync(outFile, JSON.stringify(stats, null, 2) + "\n");
  console.log("gen-stats:", JSON.stringify(stats));
}
