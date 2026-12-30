// The consent page: "Enter the code shown in Meadow Sculpt". It is the only
// page a person sees on the relay. It names the app asking and, prominently,
// where the grant will be sent (the redirect host), as the MCP authorization
// spec asks, with an extra warning when that is a loopback address.

import { escapeHtml, isLoopbackRedirect } from "./util";

interface PageInput {
  base: string;
  params: Record<string, string>;
  client?: { client_name: string };
  error?: string;
  fatal?: string;
  status?: number;
}

export const STYLE = `
body{font-family:system-ui,-apple-system,"Segoe UI",Roboto,sans-serif;background:#10140f;color:#e8eee4;margin:0;display:flex;min-height:100vh;align-items:center;justify-content:center}
main{max-width:26rem;padding:2rem;background:#1a2018;border-radius:14px;box-shadow:0 6px 30px #0008}
h1{font-size:1.3rem;margin:0 0 .8rem}p{line-height:1.45}
.dest{background:#263022;padding:.6rem .8rem;border-radius:8px;font-family:ui-monospace,monospace;word-break:break-all}
.warn{color:#f3c969}.err{color:#ff8a80}
input[type=text]{font-size:1.6rem;letter-spacing:.2em;text-transform:uppercase;width:100%;box-sizing:border-box;padding:.5rem;border-radius:8px;border:1px solid #4a5a42;background:#0d110c;color:#e8eee4;text-align:center}
.row{display:flex;gap:.6rem;margin-top:1rem}button{flex:1;font-size:1rem;padding:.7rem;border-radius:8px;border:0;cursor:pointer}
.go{background:#7cc36a;color:#10140f;font-weight:600}.no{background:#3a4436;color:#e8eee4}
small{color:#a7b3a0}
main.doc{max-width:46rem;margin:2rem 1rem}main.doc h2{font-size:1.05rem;margin:1.6rem 0 .4rem}main.doc li{line-height:1.45;margin:.25rem 0}
main.doc a{color:#9fd88f}code{font-family:ui-monospace,monospace;background:#263022;padding:.05rem .3rem;border-radius:5px;word-break:break-all}
.brand{display:flex;align-items:center;gap:.8rem}.brand img{width:56px;height:56px;border-radius:12px}
footer{margin-top:1.4rem;font-size:.85rem;color:#a7b3a0;text-align:center}footer a{color:#a7b3a0}`;

/** Links to the relay's own help and privacy pages, at the foot of every page. */
export const FOOTER = `<footer><a href="/help">Help</a> &middot; <a href="/privacy">Privacy</a></footer>`;

/**
 * Headers every relay page sends: a strict CSP (no scripts at all), no
 * framing, no referrer, no MIME sniffing. `csp` adds page-specific sources.
 */
export function pageHeaders(csp: string, cache = "no-store"): Record<string, string> {
  return {
    "Content-Type": "text/html; charset=utf-8",
    "Cache-Control": cache,
    "Content-Security-Policy": `default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; ${csp}frame-ancestors 'none'; base-uri 'none'`,
    "X-Frame-Options": "DENY",
    "Referrer-Policy": "no-referrer",
    "X-Content-Type-Options": "nosniff",
  };
}

/** The document around a page body, with the app icon as the tab icon. */
export function pageHtml(title: string, body: string, mainClass = ""): string {
  return `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>${title}</title><link rel="icon" href="/icon.png" type="image/png"><style>${STYLE}</style></head><body><main${mainClass ? ` class="${mainClass}"` : ""}>${body}${FOOTER}</main></body></html>`;
}

export function consentPage(input: PageInput): Response {
  const { params } = input;
  let destination = "";
  let formAction = "'self'";
  try {
    const u = new URL(params.redirect_uri);
    destination = u.host;
    formAction = `'self' ${u.origin}`;
  } catch {
    /* fatal below */
  }
  let body: string;
  if (input.fatal || !input.client) {
    body = `<h1>Can't connect</h1><p class="err">${escapeHtml(input.fatal ?? "Invalid request.")}</p>`;
  } else {
    const loopback = isLoopbackRedirect(params.redirect_uri);
    const hidden = Object.entries(params)
      .map(([k, v]) => `<input type="hidden" name="${escapeHtml(k)}" value="${escapeHtml(v)}">`)
      .join("");
    body = `
<h1>Connect Claude to Meadow Sculpt</h1>
<p><b>${escapeHtml(input.client.client_name)}</b> wants to control Meadow Sculpt on your device. Access will be sent to:</p>
<p class="dest">${escapeHtml(destination)}</p>
${
  loopback
    ? `<p class="warn">This is a program on your own computer (for example Claude Code). Only continue if you just started this from it.</p>`
    : destination === "claude.ai"
      ? `<p><small>That is Claude's own address.</small></p>`
      : `<p class="warn">This is not Claude's own address. Only continue if you trust it.</p>`
}
<p>In Meadow Sculpt, open <b>Claude</b> &rsaquo; <b>Connect to Claude (remote)</b>, tap <b>Get pairing code</b>, and type the code here.</p>
${input.error ? `<p class="err">${escapeHtml(input.error)}</p>` : ""}
<form method="post" action="${escapeHtml(input.base)}/authorize">
${hidden}
<input type="text" name="pairing_code" placeholder="ABCD-EFGH" autocomplete="one-time-code" autocapitalize="characters" spellcheck="false" maxlength="12" required autofocus>
<div class="row"><button class="no" name="action" value="deny" formnovalidate>Cancel</button><button class="go" name="action" value="allow">Connect</button></div>
</form>
<p><small>Claude will be able to do anything you can do in the app; every change is an undo step labelled "Claude:". You can disconnect at any time in Meadow Sculpt.</small></p>`;
  }
  return new Response(pageHtml("Connect Claude to Meadow Sculpt", body), {
    status: input.status ?? (input.fatal ? 400 : 200),
    headers: pageHeaders(`form-action ${formAction}; `),
  });
}
