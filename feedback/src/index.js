// POST /feedback from the Brim app:
//   {kind?, message, contact?, version?, os?, images?: [{type, data}], settings?}
// kind is bug, idea, praise or question. images are base64 PNG/JPEG screenshots (up to 3).
//
// Every accepted message is stored in KV first, so nothing is lost if GitHub is down. Then it
// becomes an issue on mehdiacho/brim-src, labelled `feedback`: screenshots are committed to the
// `feedback-assets` branch and embedded, and the issue lands in the Brim Dev project's Feedback
// column. Anything GitHub refused is retried by the hourly cron. Senders are limited to a few
// messages an hour by a hash of their IP; the IP itself isn't kept.

const MAX_MESSAGE = 4000;
const MAX_FIELD = 200;
const MAX_SETTINGS = 8000;
const MAX_IMAGES = 3;
const MAX_IMAGE_BYTES = 4 * 1024 * 1024;
const PER_HOUR = 6;
const KINDS = {
  bug: { title: 'Bug', label: 'bug' },
  idea: { title: 'Idea', label: 'enhancement' },
  praise: { title: 'Praise', label: null },
  question: { title: 'Question', label: 'question' },
};
const IMAGE_TYPES = { 'image/png': 'png', 'image/jpeg': 'jpg' };

const json = (body, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

const clean = (v, max) => (typeof v === 'string' ? v.replace(/\r\n?/g, '\n').trim().slice(0, max) : '');

async function sha256(text) {
  const d = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
  return [...new Uint8Array(d)].map(b => b.toString(16).padStart(2, '0')).join('');
}

// Check a screenshot: a known type, valid base64, the right magic bytes and a sane size.
function image(v) {
  if (!v || typeof v.data !== 'string' || !IMAGE_TYPES[v.type]) return null;
  let bytes;
  try {
    bytes = atob(v.data);
  } catch {
    return null;
  }
  if (!bytes.length || bytes.length > MAX_IMAGE_BYTES) return null;
  const png = bytes.startsWith('\x89PNG');
  const jpg = bytes.startsWith('\xFF\xD8\xFF');
  if ((v.type === 'image/png' && !png) || (v.type === 'image/jpeg' && !jpg)) return null;
  return { type: v.type, data: v.data };
}

async function github(env, path, init = {}) {
  const res = await fetch(`https://api.github.com${path}`, {
    ...init,
    headers: {
      authorization: `Bearer ${env.GH_TOKEN}`,
      accept: 'application/vnd.github+json',
      'user-agent': 'brim-feedback',
      'x-github-api-version': '2022-11-28',
      ...(init.body ? { 'content-type': 'application/json' } : {}),
    },
  });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(`${init.method || 'GET'} ${path}: ${res.status} ${body.message || ''}`);
  return body;
}

const graphql = (env, query, variables) =>
  github(env, '/graphql', { method: 'POST', body: JSON.stringify({ query, variables }) }).then(r => {
    if (r.errors) throw new Error(r.errors.map(e => e.message).join('; '));
    return r.data;
  });

// Turn a stored record into an issue (once): commit its screenshots, open the issue, file it
// under Feedback on the board. Returns the issue number.
async function file(env, key, record) {
  if (record.issue) return record.issue;
  const repo = env.REPO;
  const id = key.slice(3).replace(/[^0-9A-Za-z-]/g, '-');
  const links = [];
  for (const [i, img] of (record.images || []).entries()) {
    const path = `feedback/${id}/${i + 1}.${IMAGE_TYPES[img.type]}`;
    await github(env, `/repos/${repo}/contents/${path}`, {
      method: 'PUT',
      body: JSON.stringify({ message: `Feedback ${id}: screenshot ${i + 1}`, content: img.data, branch: env.ASSETS_BRANCH }),
    }).catch(e => {
      if (!/ 422 /.test(e.message)) throw e; // already committed by an earlier attempt
    });
    links.push(`![Screenshot ${i + 1}](https://github.com/${repo}/blob/${env.ASSETS_BRANCH}/${path}?raw=true)`);
  }

  const kind = KINDS[record.kind] || KINDS.idea;
  const first = record.message.split('\n')[0].slice(0, 70);
  const quote = record.message.split('\n').map(l => `> ${l}`).join('\n');
  const body = [
    quote,
    links.length ? `\n${links.join('\n\n')}` : '',
    '',
    '| | |',
    '|---|---|',
    `| Kind | ${kind.title} |`,
    `| Contact | ${record.contact ? record.contact.replace(/\|/g, '/') : '(none given)'} |`,
    `| Brim | ${record.version || '?'} |`,
    `| Windows | ${record.os || '?'} |`,
    `| Country | ${record.country || '?'} |`,
    `| Received | ${record.at} |`,
    record.settings ? `\n<details><summary>Their settings.txt</summary>\n\n\`\`\`\n${record.settings}\n\`\`\`\n</details>` : '',
    '',
    '_Sent from the feedback box in Brim. Triage it: label it, then move it to Backlog or close it._',
  ].join('\n');
  const issue = await github(env, `/repos/${repo}/issues`, {
    method: 'POST',
    body: JSON.stringify({ title: `${kind.title}: ${first}`, body, labels: ['feedback', kind.label].filter(Boolean) }),
  });

  record.issue = issue.number;
  await env.FEEDBACK.put(key, JSON.stringify(record));

  // The board is a nicety: the issue already exists if this fails.
  try {
    const add = await graphql(env, 'mutation($p:ID!,$c:ID!){addProjectV2ItemById(input:{projectId:$p,contentId:$c}){item{id}}}', {
      p: env.PROJECT_ID,
      c: issue.node_id,
    });
    await graphql(
      env,
      'mutation($p:ID!,$i:ID!,$f:ID!,$o:String!){updateProjectV2ItemFieldValue(input:{projectId:$p,itemId:$i,fieldId:$f,value:{singleSelectOptionId:$o}}){projectV2Item{id}}}',
      { p: env.PROJECT_ID, i: add.addProjectV2ItemById.item.id, f: env.STATUS_FIELD, o: env.FEEDBACK_OPTION },
    );
  } catch (e) {
    console.error('board failed', e.message);
  }
  return issue.number;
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
    const images = Array.isArray(body.images) ? body.images.slice(0, MAX_IMAGES).map(image) : [];
    if (images.some(i => !i)) return json({ error: 'screenshots must be PNG or JPEG, up to 4 MB each' }, 400);

    const who = await sha256((req.headers.get('cf-connecting-ip') || '') + 'brim');
    const hour = Math.floor(Date.now() / 3_600_000);
    const rateKey = `rate:${who.slice(0, 16)}:${hour}`;
    const sent = +(await env.FEEDBACK.get(rateKey)) || 0;
    if (sent >= PER_HOUR) return json({ error: 'too many messages, try again later' }, 429);
    await env.FEEDBACK.put(rateKey, String(sent + 1), { expirationTtl: 3700 });

    const at = new Date().toISOString();
    const record = {
      at,
      kind: KINDS[body.kind] ? body.kind : 'idea',
      message,
      contact: clean(body.contact, MAX_FIELD),
      version: clean(body.version, 40),
      os: clean(body.os, 80),
      settings: clean(body.settings, MAX_SETTINGS),
      country: req.cf?.country || '',
      images,
    };
    const key = `fb:${at}:${crypto.randomUUID().slice(0, 8)}`;
    await env.FEEDBACK.put(key, JSON.stringify(record));

    try {
      const issue = await file(env, key, record);
      return json({ ok: true, filed: true, issue });
    } catch (e) {
      // Stored already; the hourly cron files it once GitHub answers.
      console.error('filing failed', e.message);
      return json({ ok: true, filed: false });
    }
  },

  // Hourly: file anything from the last week that GitHub refused the first time.
  async scheduled(_event, env) {
    const since = new Date(Date.now() - 7 * 86_400_000).toISOString();
    let cursor;
    do {
      const page = await env.FEEDBACK.list({ prefix: 'fb:', cursor });
      for (const { name } of page.keys) {
        if (name.slice(3) < since) continue;
        const record = JSON.parse((await env.FEEDBACK.get(name)) || 'null');
        if (!record || record.issue) continue;
        try {
          await file(env, name, record);
        } catch (e) {
          console.error('retry failed', name, e.message);
        }
      }
      cursor = page.list_complete ? undefined : page.cursor;
    } while (cursor);
  },
};
