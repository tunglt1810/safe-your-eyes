const MAX_BODY_BYTES = 16 * 1024;
const MAX_MESSAGE_CHARS = 2000;
const MAX_CONTACT_CHARS = 200;
const MAX_META_CHARS = 32;

const reply = (status, error) =>
  Response.json(error ? { ok: false, error } : { ok: true }, { status });

async function readBody(request) {
  const chunks = [];
  let size = 0;
  for await (const chunk of request.body ?? []) {
    size += chunk.byteLength;
    if (size > MAX_BODY_BYTES) return null;
    chunks.push(chunk);
  }
  return new Blob(chunks).text();
}

const cleanText = (value, max) => {
  if (typeof value !== "string") return null;
  const text = value.trim();
  return text && [...text].length <= max ? text : null;
};

export default {
  async fetch(request, env) {
    if (new URL(request.url).pathname !== "/feedback") return reply(404, "The path does not exist.");
    if (request.method !== "POST") return reply(405, "Use the POST method.");

    const ip = request.headers.get("CF-Connecting-IP") ?? "unknown";
    const { success } = await env.RATE_LIMITER.limit({ key: ip });
    if (!success) return reply(429, "Too many requests. Wait one minute. Then send the request again.");

    const raw = await readBody(request);
    if (raw === null) return reply(413, "The request body is too large.");

    let body;
    try {
      body = JSON.parse(raw);
    } catch {
      return reply(400, "The request body is not valid JSON.");
    }

    const message = cleanText(body?.message, MAX_MESSAGE_CHARS);
    if (!message) return reply(400, `The message must have 1 to ${MAX_MESSAGE_CHARS} characters.`);

    let contact = null;
    if (body.contact != null && body.contact !== "") {
      contact = cleanText(body.contact, MAX_CONTACT_CHARS);
      if (!contact) return reply(400, `The contact must have 1 to ${MAX_CONTACT_CHARS} characters.`);
    }

    const meta = ["app_version", "os", "arch", "locale"].map((key) => cleanText(body[key], MAX_META_CHARS));
    if (meta.includes(null)) return reply(400, "The app version, os, arch, or locale is not valid.");

    await env.DB.prepare(
      "INSERT INTO feedback (message, contact, app_version, os, arch, locale) VALUES (?, ?, ?, ?, ?, ?)",
    )
      .bind(message, contact, ...meta)
      .run();
    return reply(201);
  },

  async scheduled(_event, env) {
    await env.DB.prepare(
      "DELETE FROM feedback WHERE created_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-12 months')",
    ).run();

    const { count, lastId } = await env.DB.prepare(
      "SELECT COUNT(*) AS count, MAX(id) AS lastId FROM feedback WHERE notified = 0",
    ).first();
    if (count === 0) return;

    const response = await fetch("https://api.resend.com/emails", {
      method: "POST",
      headers: { Authorization: `Bearer ${env.RESEND_API_KEY}`, "Content-Type": "application/json" },
      body: JSON.stringify({
        from: "Safe Your Eyes <onboarding@resend.dev>",
        to: env.NOTIFY_EMAIL,
        subject: `Safe Your Eyes: new feedback (${count})`,
        text: `Number of new feedback messages: ${count}`,
      }),
    });
    if (!response.ok) throw new Error(`Resend returned HTTP status ${response.status}.`);

    await env.DB.prepare("UPDATE feedback SET notified = 1 WHERE notified = 0 AND id <= ?").bind(lastId).run();
  },
};
