# Feedback Worker

This Cloudflare Worker receives feedback from the app and writes it to a D1 database.
Each day, the Worker deletes feedback that is older than 12 months.
If there is new feedback, the Worker then sends one email through Resend. The email contains only the number of new messages.

## Deploy

1. Sign in: `npx wrangler login`
2. Create the database: `npx wrangler d1 create safe-your-eyes-feedback`
3. Copy `database_id` to `wrangler.jsonc`.
4. Create the table: `npx wrangler d1 execute safe-your-eyes-feedback --remote --file schema.sql`
5. Set the Resend API key: `npx wrangler secret put RESEND_API_KEY`
6. Set the email address of the Resend account: `npx wrangler secret put NOTIFY_EMAIL`
7. Deploy the Worker: `npx wrangler deploy`

## Read feedback

```bash
npx wrangler d1 execute safe-your-eyes-feedback --remote --command "SELECT * FROM feedback ORDER BY id DESC LIMIT 50"
```
