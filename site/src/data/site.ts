/**
 * Every claim the public page makes about the project, in one place.
 *
 * The numbers come from `stats.json`, which `scripts/gen-stats.mjs` derives from
 * the repository (Cargo.toml version, test count, module list) before each
 * build. Do not hand-edit a count into the prose.
 */
import stats from "./stats.json";

export const site = {
  name: "remembera",
  brand: "Hilbras",
  product: "Remembera",
  title: "Remembera — a fast, secure memory system for AI assistants",
  description: `Remembera is a single Rust binary for durable AI memory: ${stats.memoryTypes} memory types, hybrid retrieval, ${stats.mcpTools} MCP tools, an HTTP API, encryption at rest and a CLI. SQLite-backed, no runtime dependencies.`,
  shortDescription: `Durable, inspectable memory for AI assistants — one Rust binary, SQLite, encrypted at rest.`,
  version: stats.versionLabel,
  testCount: stats.tests,
  memoryTypes: stats.memoryTypes,
  mcpTools: stats.mcpTools,
  httpRoutes: stats.httpRoutes,
  cliCommands: stats.cliCommands,
  modules: stats.modules,

  /** The public origin: every URL and sitemap entry derives from this value. */
  url: "https://remembera.hilbras.com",
  repository: "https://github.com/Hilbras/Remembra",
  releases: "https://github.com/Hilbras/Remembra/releases",
  changelog: "https://github.com/Hilbras/Remembra/blob/main/CHANGELOG.md",
  organization: "https://www.hilbras.com",
  docs: "/docs/",
  license: "MIT",
  licenseUrl: "https://github.com/Hilbras/Remembra/blob/main/LICENSE",
} as const;

/**
 * The surfaces strip. Held as data because the marquee renders the list twice
 * to make the loop seamless, and two hand-maintained copies drift apart.
 */
export const surfaces = [
  { initial: "C", name: "CLI" },
  { initial: "H", name: "HTTP API" },
  { initial: "M", name: "MCP server" },
  { initial: "D", name: "Dashboard" },
  { initial: "S", name: "SQLite + FTS5" },
  { initial: "E", name: "AES-256-GCM" },
  { initial: "R", name: "Hybrid retrieval" },
  { initial: "T", name: "Trust & provenance" },
  { initial: "L", name: "Lessons" },
  { initial: "P", name: "Pattern mining" },
  { initial: "I", name: "Insights" },
  { initial: "J", name: "Durable jobs" },
] as const;
