// POST /feedback {message, contact?, version?, os?} from the Brim app.
//
// Every accepted message is stored in KV first (so nothing is lost if mail fails), then mailed.
// Senders are limited to a few messages an hour by a hash of their IP; the IP itself isn't kept.

import { EmailMessage } from 'cloudflare:email';

const MAX_MESSAGE = 4000;
const MAX_FIELD = 200;
const PER_HOUR = 6;

const json = (body, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

const clean = (v, max) => (typeof v === 'string' ? v.replace(/\r\n?/g, '\n').trim().slice(0, max) : '');

async function sha256(text) {
  const d = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
  return [...new Uint8Array(d)].map(b => b.toString(16).padStart(2, '0')).join('');
}

// A plain-text message, base64-encoded so any language and line length survives transport.
function mime({ from, to, replyTo, subject, text }) {
  const b64 = s => btoa(String.fromCharCode(...new TextEncoder().encode(s)));
  const headers = [
    `From: Brim feedback <${from}>`,
    `To: ${to}`,
    replyTo && `Reply-To: ${replyTo}`,
    `Subject: =?UTF-8?B?${b64(subject)}?=`,
    `Message-ID: <${crypto.randomUUID()}@${from.split('@')[1]}>`,
    `Date: ${new Date().toUTCString()}`,
    'MIME-Version: 1.0',
    'Content-Type: text/plain; charset=utf-8',
    'Content-Transfer-Encoding: base64',
  ];
  return headers.filter(Boolean).join('\r\n') + '\r\n\r\n' + b64(text).replace(/.{76}/g, '$&\r\n');
}

export default {
  async fetch(req, env) {
    const url = new URL(req.url);
    if (req.method === 'GET' && url.pathname === '/') return new Response('Brim feedback endpoint\n');
    if (req.method !== 'POST' || url.pathname !== '/feedback') return json({ error: 'not found' }, 404);

    let body;
    try {
      body = await req.json();
    } catch {
      return json({ error: 'expected JSON' }, 400);
    }
    const message = clean(body.message, MAX_MESSAGE);
    if (!message) return json({ error: 'message is empty' }, 400);
    const contact = clean(body.contact, MAX_FIELD);
    const version = clean(body.version, 40);
    const os = clean(body.os, 80);

    const who = await sha256((req.headers.get('cf-connecting-ip') || '') + 'brim');
    const hour = Math.floor(Date.now() / 3_600_000);
    const rateKey = `rate:${who.slice(0, 16)}:${hour}`;
    const sent = +(await env.FEEDBACK.get(rateKey)) || 0;
    if (sent >= PER_HOUR) return json({ error: 'too many messages, try again later' }, 429);
    await env.FEEDBACK.put(rateKey, String(sent + 1), { expirationTtl: 3700 });

    const at = new Date().toISOString();
    const record = { at, message, contact, version, os, country: req.cf?.country || '' };
    await env.FEEDBACK.put(`fb:${at}:${crypto.randomUUID().slice(0, 8)}`, JSON.stringify(record));

    const replyTo = /^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(contact) ? contact : '';
    const first = message.split('\n')[0].slice(0, 60);
    const text = `${message}\n\n--\nFrom: ${contact || '(no contact given)'}\nBrim ${version || '?'} on ${os || '?'}\nCountry: ${record.country || '?'}\nReceived: ${at}\n`;
    try {
      const raw = mime({ from: env.FROM, to: env.TO, replyTo, subject: `Brim feedback: ${first}`, text });
      await env.EMAIL.send(new EmailMessage(env.FROM, env.TO, raw));
    } catch (e) {
      // Stored already; the mail can be resent from KV.
      console.error('mail failed', e && e.message);
      return json({ ok: true, mailed: false });
    }
    return json({ ok: true, mailed: true });
  },
};
