# A Drizzle project that pins pnpm (2026-12-09)

Does a first `migate check` work where `package.json` names pnpm under `devEngines`, as `pnpm init` writes it? A small
project made for the test, with the real tools: drizzle-kit 0.31.11, drizzle-orm 0.45.4, `@libsql/client` 0.18.0,
pnpm 12.9.1, npm 11.19.1, SQLite, macOS. Its one test inserts a user with a `plan`.

| Change on the branch | Released 0.2.0 | After the fix |
|---|---|---|
| add a nullable column | exit 3: npm refuses `npx --no drizzle-kit migrate` (`EBADDEVENGINES`) | exit 0 |
| drop `users.plan`, which the live version writes | not run | exit 2: MG201, MG212 (`src/schema.ts:2`), MG810 |

With a `packageManager` pin too, the install `migate init` writes failed the same way (`npx --yes pnpm@12.9.1 install`,
exit 1) and works with `--force` (exit 0).

Seen on the way: pnpm 12 fails an install until the project records which packages may run install scripts
(`allowBuilds` in `pnpm-workspace.yaml`). migate reports that as the setup command failing, which it is. `migate init`
did not recognise the `turso` dialect as SQLite, so it wrote no `[sandbox]`; it was written by hand.

Not covered: Prisma, Payload and Wrangler in such a project, PostgreSQL, Linux, yarn.
