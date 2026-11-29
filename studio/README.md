# Adversary Studio

Studio is the read-only web frontend for inspecting Adversary run artifacts. The starter screen provides the run-list layout. The local Rust server and artifact loading are tracked in the delivery plan.

From the repository root, use pnpm 12 with Node.js 22.12 or newer:

```sh
pnpm install --frozen-lockfile
pnpm dev
```

Run `pnpm typecheck`, `pnpm lint`, `pnpm format:check`, and `pnpm build` from the root. Use `pnpm format` to apply formatting. Vite writes production assets to `studio/dist/`.

- `src/features/runs/` contains the Studio run-list screen.
- `src/components/ui/` contains shadcn primitives.
- `src/lib/` contains shared utilities.
- `src/index.css` contains the Tailwind and shadcn theme.

Add components from the repository root with `pnpm --filter @adversary/studio exec shadcn add <component>`.
