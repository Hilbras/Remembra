# Remembera public site

Astro 7 landing page and Starlight documentation for
[remembera.hilbras.com](https://remembera.hilbras.com).

## Development

```bash
pnpm install
pnpm dev       # http://localhost:4321
pnpm build     # static output in dist/
pnpm preview
```

## Build facts

`scripts/gen-stats.mjs` derives the public counts from the Rust repository before
building: version, test count, memory types, MCP tools, HTTP routes, CLI
commands, and modules. The landing page does not hand-type these numbers.

## Output

The build emits:

- static landing page at `/`
- Starlight docs at `/docs/`
- Pagefind search assets
- sitemap and `robots.txt`
- `llms.txt` for AI-readable documentation discovery
- self-hosted Geist fonts and Remembera brand assets
- canonical URLs, Open Graph/Twitter cards, JSON-LD SoftwareApplication and
  TechArticle/BreadcrumbList data

## Deployment

The root `vercel.json` deploys this directory as an Astro static project:

- install: `pnpm install`
- build: `node scripts/gen-stats.mjs && astro build`
- output: `dist`
- production domain: `remembera.hilbras.com`

The domain must be attached in the Vercel project and pointed through the
Hilbras DNS account.
