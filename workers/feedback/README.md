# Feedback Worker

This Cloudflare Worker receives feedback from the app and writes it to a D1 database.

## Deploy

1. Sign in: `npx wrangler login`
2. Create the database: `npx wrangler d1 create safe-your-eyes-feedback`
3. Copy `database_id` to `wrangler.jsonc`.
4. Create the table: `npx wrangler d1 execute safe-your-eyes-feedback --remote --file schema.sql`
5. Deploy the Worker: `npx wrangler deploy`

## Read feedback

```bash
npx wrangler d1 execute safe-your-eyes-feedback --remote --command "SELECT * FROM feedback ORDER BY id DESC LIMIT 50"
```
