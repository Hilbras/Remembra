import sitemap from "@astrojs/sitemap";
import starlight from "@astrojs/starlight";
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { defineConfig } from "astro/config";

const projectRoot = process.cwd();

/*
 * `lastmod` per URL, from git.
 *
 * The date comes from the last commit that touched the page's source — real
 * evidence of a change, not the build time, which would mark every page as new
 * on every deploy and teach crawlers to ignore it.
 */
const CONTENT_ROOTS = ["src/content/docs/docs", "src/pages"];

function gitMtime(file) {
  try {
    const stamp = execFileSync("git", ["log", "-1", "--format=%cI", "--", file], {
      cwd: projectRoot,
      encoding: "utf8",
    }).trim();
    return stamp ? new Date(stamp) : null;
  } catch {
    return null;
  }
}

/** Maps a built URL path to the source file that produces it. */
function sourceDatesByPath() {
  const byPath = new Map();
  const walk = (root) => {
    const dir = join(projectRoot, root);
    let entries;
    try {
      entries = readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const rel = join(root, entry.name);
      if (entry.isDirectory()) {
        walk(rel);
        continue;
      }
      if (!/\.(md|mdx|astro)$/.test(entry.name)) continue;

      const date = gitMtime(join(projectRoot, rel));
      if (!date) continue;

      let path;
      if (rel.startsWith("src/pages/")) {
        path = rel.replace(/^src\/pages\//, "/").replace(/\.(md|mdx|astro)$/, "");
      } else {
        path = "/" + rel.replace(/^src\/content\/docs\/docs\//, "").replace(/\.(md|mdx|astro)$/, "");
        path = `/docs/${path.replace(/^\/+/, "")}`;
      }
      if (path.endsWith("/index")) path = path.slice(0, -"index".length);
      if (!path.endsWith("/")) path = `${path}/`;
      path = path.replace(/\/\//g, "/");

      byPath.set(path, date);
    }
  };
  for (const root of CONTENT_ROOTS) walk(root);
  return byPath;
}

/*
 * `site` is the one place the public origin is written: the canonical URL, the
 * og:url, the og:image and every sitemap entry derive from it.
 */
export default defineConfig({
  site: "https://remembera.hilbras.com",
  trailingSlash: "always",
  integrations: [
    starlight({
      title: "Remembera",
      description:
        "A fast, secure, two-tier memory system for AI assistants — one Rust binary, SQLite, encrypted at rest, HTTP, MCP and CLI.",
      logo: {
        src: "./public/brand/logo-mark.svg",
        replacesTitle: false,
      },
      social: [
        {
          icon: "github",
          label: "GitHub",
          href: "https://github.com/Hilbras/Remembra",
        },
      ],
      editLink: {
        baseUrl: "https://github.com/Hilbras/Remembra/edit/main/site/",
      },
      sidebar: [
        {
          label: "Start here",
          items: [
            { label: "Documentation", link: "/docs/" },
            { label: "Getting started", link: "/docs/getting-started/" },
            { label: "CLI reference", link: "/docs/cli/" },
          ],
        },
        {
          label: "Interfaces",
          items: [
            { label: "HTTP API", link: "/docs/http-api/" },
            { label: "MCP", link: "/docs/mcp/" },
          ],
        },
        {
          label: "Concepts",
          items: [
            { label: "Features", link: "/docs/features/" },
            { label: "Retrieval", link: "/docs/retrieval/" },
            { label: "Architecture", link: "/docs/architecture/" },
            { label: "Security", link: "/docs/security/" },
          ],
        },
        {
          label: "Reference",
          items: [
            { label: "Configuration", link: "/docs/configuration/" },
            { label: "Development", link: "/docs/development/" },
            { label: "Changelog", link: "/docs/changelog/" },
          ],
        },
      ],
      customCss: ["./src/styles/custom.css"],
      components: {
        Head: "./src/components/DocsHead.astro",
      },
    }),
    sitemap({
      filter: (page) => !page.endsWith("/404/"),
      serialize(item) {
        const pathname = new URL(item.url).pathname;
        const dates = sourceDatesByPath();
        const lastmod =
          dates.get(pathname) ??
          dates.get(pathname.endsWith("/") ? pathname.slice(0, -1) : `${pathname}/`);
        return lastmod ? { ...item, lastmod } : item;
      },
    }),
  ],
  build: {
    inlineStylesheets: "auto",
  },
});
