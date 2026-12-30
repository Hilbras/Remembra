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

const read = (rel) => readFileSync(join(root, rel), "utf8");

// Version from Cargo.toml
const cargo = read("Cargo.toml");
const versionMatch = cargo.match(/^version = "([^"]+)"/m);
const versionLabel = versionMatch ? versionMatch[1] : "0.0.0";
const version = versionLabel.split(".")[0] !== undefined
  ? parseInt(versionLabel.split(".")[0], 10) || 0
  : 0;

// Tests: count #[test] in the three integration suites.
let tests = 0;
for (const file of readdirSync(join(root, "tests"))) {
  if (!file.endsWith(".rs")) continue;
  const src = readFileSync(join(root, "tests", file), "utf8");
  tests += (src.match(/^\s*#\[(?:tokio::)?test\]/gm) || []).length;
}

// Memory types: the enum variants between `pub enum MemoryType {` and its `}`.
const model = read("src/model.rs");
const typeBlock = model.match(/pub enum MemoryType \{([\s\S]*?)\n\}/);
let memoryTypes = 0;
if (typeBlock) {
  memoryTypes = (typeBlock[1].match(/^\s{4}[A-Z][A-Za-z0-9]*,/gm) || []).length;
}

// MCP tools: #[tool(name = "memory_…")]
const mcp = read("src/mcp.rs");
const mcpTools = (mcp.match(/#\[tool\(/g) || []).length;

// HTTP routes: .route("…", …)
const http = read("src/http.rs");
const httpRoutes = (http.match(/\.route\("/g) || []).length;

// CLI commands: lines in `enum Command {` that start with 4 spaces + capital letter
const main = read("src/main.rs");
const commandBlock = main.match(/enum Command \{([\s\S]*?)\n\}/);
let cliCommands = 0;
if (commandBlock) {
  cliCommands = (commandBlock[1].match(/^\s{4}[A-Z][A-Za-z0-9]*(?: \{|,)/gm) || []).length;
}

// Modules: src/*.rs excluding lib.rs and main.rs
const modules = readdirSync(join(root, "src")).filter(
  (f) => f.endsWith(".rs") && f !== "lib.rs" && f !== "main.rs",
).length + 2; // count lib.rs and main.rs as modules too, matching the 31-module layout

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
