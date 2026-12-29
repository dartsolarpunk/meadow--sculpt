// Meadow Sculpt connector relay (RFC 0092 §6), a Cloudflare Worker.
//
//   Claude (the user's own account) --HTTPS MCP, OAuth bearer--> /mcp
//   Meadow Sculpt on the device --outbound WebSocket, device token--> /device
//
// The Worker is its own OAuth 2.1 authorization server (RFC 8414 metadata,
// RFC 7591 dynamic registration, PKCE S256, RFC 8707 resource binding,
// rotating refresh tokens). Its "sign-in" is the pairing code the app shows:
// typing it binds the grant to that one device. There are no user accounts.

import { Directory } from "./directory";
import { DeviceRelay, type OAuthResult } from "./device";
import { consentPage } from "./page";
import { helpPage, iconPng, iconSvg, privacyPage } from "./pages";
import { base64url, base64urlDecode, hmac, parseToken, randomHex, redirectAllowed, redirectMatches, safeEqual } from "./util";

export { Directory, DeviceRelay };

export interface Env {
  DEVICE: DurableObjectNamespace<DeviceRelay>;
  DIRECTORY: DurableObjectNamespace<Directory>;
  /** Optional: the public origin, when it differs from the request's (e.g. behind a proxy). */
  PUBLIC_URL?: string;
  /** Optional: extra exact redirect URIs to allow, comma-separated (other MCP clients). */
  EXTRA_REDIRECT_URIS?: string;
}

const SCOPE = "meadow";
const CORS: Record<string, string> = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET, POST, DELETE, OPTIONS",
  "Access-Control-Allow-Headers": "Authorization, Content-Type, Mcp-Protocol-Version, Mcp-Session-Id, Last-Event-ID",
  "Access-Control-Expose-Headers": "WWW-Authenticate, Mcp-Session-Id",
  "Access-Control-Max-Age": "86400",
};

function json(value: unknown, status = 200, extra: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(value), {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store", ...CORS, ...extra },
  });
}

function oauthError(error: string, description: string, status = 400): Response {
  return json({ error, error_description: description }, status);
}

function origin(request: Request, env: Env): string {
  return (env.PUBLIC_URL || new URL(request.url).origin).replace(/\/+$/, "");
}

function extraRedirects(env: Env): string[] {
  return (env.EXTRA_REDIRECT_URIS ?? "")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
}

function directory(env: Env) {
  return env.DIRECTORY.get(env.DIRECTORY.idFromName("directory"));
}

function device(env: Env, id: string) {
  return env.DEVICE.get(env.DEVICE.idFromName(id));
}

function clientIp(request: Request): string {
  return request.headers.get("CF-Connecting-IP") ?? "local";
}

// ---------------------------------------------------------------------------
// Stateless OAuth clients. Dynamic registration happens on every fresh
// connection from Claude, so instead of storing each client the relay signs
// its redirect URIs into the client id itself.

interface ClientInfo {
  redirect_uris: string[];
  client_name: string;
}

async function makeClientId(env: Env, info: ClientInfo): Promise<string> {
  const payload = base64url(new TextEncoder().encode(JSON.stringify({ r: info.redirect_uris, n: info.client_name, j: randomHex(8) })));
  const mac = await hmac(await directory(env).clientKey(), payload);
  return `mcc_${payload}.${mac}`;
}

async function readClientId(env: Env, clientId: string | null): Promise<ClientInfo | null> {
  if (!clientId || clientId.length > 4096) return null;
  const m = /^mcc_([A-Za-z0-9_-]+)\.([A-Za-z0-9_-]+)$/.exec(clientId);
  if (!m) return null;
  if (!safeEqual(await hmac(await directory(env).clientKey(), m[1]), m[2])) return null;
  const bytes = base64urlDecode(m[1]);
  if (!bytes) return null;
  try {
    const v = JSON.parse(new TextDecoder().decode(bytes));
    if (!Array.isArray(v.r) || typeof v.n !== "string") return null;
    return { redirect_uris: v.r, client_name: v.n };
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// Metadata.

function protectedResource(base: string) {
  return {
    resource: `${base}/mcp`,
    authorization_servers: [base],
    bearer_methods_supported: ["header"],
    scopes_supported: [SCOPE],
    resource_name: "Meadow Sculpt",
    resource_documentation: `${base}/help`,
    resource_policy_uri: `${base}/privacy`,
  };
}

function authorizationServer(base: string) {
  return {
    issuer: base,
    authorization_endpoint: `${base}/authorize`,
    token_endpoint: `${base}/token`,
    registration_endpoint: `${base}/register`,
    revocation_endpoint: `${base}/revoke`,
    response_types_supported: ["code"],
    response_modes_supported: ["query"],
    grant_types_supported: ["authorization_code", "refresh_token"],
    code_challenge_methods_supported: ["S256"],
    token_endpoint_auth_methods_supported: ["none"],
    revocation_endpoint_auth_methods_supported: ["none"],
    scopes_supported: [SCOPE, "offline_access"],
    authorization_response_iss_parameter_supported: true,
    service_documentation: `${base}/help`,
    op_policy_uri: `${base}/privacy`,
  };
}

function unauthorized(base: string, invalid: boolean): Response {
  const params = [`resource_metadata="${base}/.well-known/oauth-protected-resource"`, `scope="${SCOPE}"`];
  if (invalid) params.unshift('error="invalid_token"');
  return json({ error: invalid ? "invalid_token" : "unauthorized" }, 401, {
    "WWW-Authenticate": `Bearer ${params.join(", ")}`,
  });
}

// ---------------------------------------------------------------------------
// Endpoints.

async function register(request: Request, env: Env): Promise<Response> {
  let body: Record<string, unknown>;
  try {
    const text = await request.text();
    if (text.length > 16 * 1024) return oauthError("invalid_client_metadata", "registration too large");
    body = JSON.parse(text);
  } catch {
    return oauthError("invalid_client_metadata", "body must be JSON");
  }
  const uris = body.redirect_uris;
  if (!Array.isArray(uris) || uris.length === 0 || uris.length > 10 || !uris.every((u) => typeof u === "string")) {
    return oauthError("invalid_redirect_uri", "redirect_uris must list 1 to 10 URIs");
  }
  const extra = extraRedirects(env);
  const refused = (uris as string[]).filter((u) => !redirectAllowed(u, extra));
  if (refused.length) {
    return oauthError(
      "invalid_redirect_uri",
      `redirect URI not allowed: ${refused[0]} (Claude's callback and loopback redirects are accepted)`,
    );
  }
  const method = body.token_endpoint_auth_method ?? "none";
  if (method !== "none") return oauthError("invalid_client_metadata", "only public clients (auth method none)");
  const name = typeof body.client_name === "string" ? body.client_name.slice(0, 80) : "MCP client";
  const info = { redirect_uris: uris as string[], client_name: name };
  return json(
    {
      client_id: await makeClientId(env, info),
      client_id_issued_at: Math.floor(Date.now() / 1000),
      client_name: name,
      redirect_uris: info.redirect_uris,
      grant_types: ["authorization_code", "refresh_token"],
      response_types: ["code"],
      token_endpoint_auth_method: "none",
    },
    201,
  );
}

type AuthParams = Record<string, string> & {
  response_type: string;
  client_id: string;
  redirect_uri: string;
  code_challenge: string;
  code_challenge_method: string;
  state: string;
  scope: string;
  resource: string;
};

const AUTH_FIELDS: (keyof AuthParams)[] = [
  "response_type",
  "client_id",
  "redirect_uri",
  "code_challenge",
  "code_challenge_method",
  "state",
  "scope",
  "resource",
];

function readAuthParams(get: (k: string) => string | null): AuthParams {
  const p = {} as AuthParams;
  for (const k of AUTH_FIELDS) p[k] = (get(k) ?? "").slice(0, 2048);
  return p;
}

function redirectWith(uri: string, params: Record<string, string>): Response {
  const u = new URL(uri);
  for (const [k, v] of Object.entries(params)) if (v) u.searchParams.set(k, v);
  return new Response(null, { status: 302, headers: { Location: u.toString(), "Cache-Control": "no-store" } });
}

/**
 * Check an authorization request. Problems with the client or redirect are
 * shown on the page (never redirected to an unchecked address); problems
 * with the rest go back to the client as OAuth errors.
 */
async function checkAuth(p: AuthParams, base: string, env: Env): Promise<{ client: ClientInfo } | Response> {
  const client = await readClientId(env, p.client_id);
  if (!client) return consentPage({ base, params: p, fatal: "This sign-in link isn't valid (unknown client). Start again from Claude." });
  if (!redirectMatches(client.redirect_uris, p.redirect_uri)) {
    return consentPage({ base, params: p, fatal: "This sign-in link isn't valid (redirect address not registered). Start again from Claude." });
  }
  const fail = (error: string, description: string) =>
    redirectWith(p.redirect_uri, { error, error_description: description, state: p.state, iss: base });
  if (p.response_type !== "code") return fail("unsupported_response_type", "only response_type=code");
  if (p.code_challenge_method !== "S256" || !/^[A-Za-z0-9_-]{43}$/.test(p.code_challenge)) {
    return fail("invalid_request", "PKCE with code_challenge_method=S256 is required");
  }
  if (p.resource && p.resource.replace(/\/+$/, "") !== `${base}/mcp`) {
    return fail("invalid_target", `this server's resource is ${base}/mcp`);
  }
  const scopes = p.scope.split(/\s+/).filter(Boolean);
  if (scopes.some((s) => s !== SCOPE && s !== "offline_access")) return fail("invalid_scope", `scopes: ${SCOPE}`);
  return { client };
}

async function authorizeGet(request: Request, env: Env): Promise<Response> {
  const base = origin(request, env);
  const url = new URL(request.url);
  const p = readAuthParams((k) => url.searchParams.get(k));
  const checked = await checkAuth(p, base, env);
  if (checked instanceof Response) return checked;
  return consentPage({ base, params: p, client: checked.client });
}

async function authorizePost(request: Request, env: Env): Promise<Response> {
  const base = origin(request, env);
  const form = await request.formData();
  const get = (k: string) => {
    const v = form.get(k);
    return typeof v === "string" ? v : null;
  };
  const p = readAuthParams(get);
  const checked = await checkAuth(p, base, env);
  if (checked instanceof Response) return checked;
  if (get("action") === "deny") {
    return redirectWith(p.redirect_uri, { error: "access_denied", error_description: "the user declined", state: p.state, iss: base });
  }
  const claim = await directory(env).claim(get("pairing_code") ?? "", clientIp(request));
  if (!claim.ok) {
    const message = {
      rate_limited: "Too many tries. Wait ten minutes and try again.",
      bad_code: "That code doesn't match. Check the code shown in Meadow Sculpt and try again.",
      expired: "That code has expired. Get a new code in Meadow Sculpt and try again.",
    }[claim.error];
    return consentPage({ base, params: p, client: checked.client, error: message, status: claim.error === "rate_limited" ? 429 : 400 });
  }
  const code = await device(env, claim.device).issueCode({
    device: claim.device,
    client: p.client_id,
    redirect: p.redirect_uri,
    challenge: p.code_challenge,
    resource: `${base}/mcp`,
    scope: SCOPE,
  });
  if (!code) {
    return consentPage({ base, params: p, client: checked.client, error: "That device was removed. Get a new code in Meadow Sculpt.", status: 400 });
  }
  return redirectWith(p.redirect_uri, { code, state: p.state, iss: base });
}

async function token(request: Request, env: Env): Promise<Response> {
  const base = origin(request, env);
  const type = request.headers.get("Content-Type") ?? "";
  if (!type.startsWith("application/x-www-form-urlencoded")) {
    return oauthError("invalid_request", "use application/x-www-form-urlencoded");
  }
  const form = new URLSearchParams(await request.text());
  const clientId = form.get("client_id");
  if (!(await readClientId(env, clientId))) return oauthError("invalid_client", "unknown client", 401);
  const resource = form.get("resource");
  if (resource !== null && resource.replace(/\/+$/, "") !== `${base}/mcp`) {
    return oauthError("invalid_target", `this server's resource is ${base}/mcp`);
  }
  const want = resource === null ? null : `${base}/mcp`;
  let outcome: OAuthResult;
  switch (form.get("grant_type")) {
    case "authorization_code": {
      const code = form.get("code") ?? "";
      const parsed = parseToken(code);
      if (!parsed || parsed.kind !== "msc") return oauthError("invalid_grant", "unknown authorization code");
      outcome = await device(env, parsed.device).exchangeCode({
        code,
        client: clientId!,
        redirect: form.get("redirect_uri") ?? "",
        verifier: form.get("code_verifier") ?? "",
        resource: want,
      });
      break;
    }
    case "refresh_token": {
      const refresh = form.get("refresh_token") ?? "";
      const parsed = parseToken(refresh);
      if (!parsed || parsed.kind !== "msr") return oauthError("invalid_grant", "unknown refresh token");
      outcome = await device(env, parsed.device).refreshGrant({ refresh, client: clientId!, resource: want });
      break;
    }
    default:
      return oauthError("unsupported_grant_type", "authorization_code or refresh_token");
  }
  if (!outcome.ok) return oauthError(outcome.error, outcome.description);
  return json(outcome.tokens);
}

async function revoke(request: Request, env: Env): Promise<Response> {
  const form = new URLSearchParams(await request.text());
  const raw = form.get("token") ?? "";
  const parsed = parseToken(raw);
  if (parsed && (parsed.kind === "msa" || parsed.kind === "msr")) await device(env, parsed.device).revokeToken(raw);
  return json({}); // RFC 7009 §2.2: 200 whether or not the token was known
}

async function mcp(request: Request, env: Env): Promise<Response> {
  const base = origin(request, env);
  const auth = request.headers.get("Authorization") ?? "";
  const m = /^Bearer\s+(\S+)$/i.exec(auth);
  if (!m) return unauthorized(base, false);
  const parsed = parseToken(m[1]);
  if (!parsed || parsed.kind !== "msa") return unauthorized(base, true);
  if (request.method !== "POST") {
    // No server-initiated stream: every answer comes back on its POST.
    return new Response(null, { status: 405, headers: { Allow: "POST", ...CORS } });
  }
  const reply = await device(env, parsed.device).mcp(m[1], await request.text(), `${base}/mcp`);
  if (reply.status === 401) return unauthorized(base, true);
  const headers: Record<string, string> = { "Cache-Control": "no-store", ...CORS };
  if (reply.status !== 202) headers["Content-Type"] = "application/json";
  return new Response(reply.body, { status: reply.status, headers });
}

async function deviceSocket(request: Request, env: Env): Promise<Response> {
  if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
    return new Response("Meadow Sculpt connects here with a WebSocket.", { status: 426 });
  }
  const headers = new Headers(request.headers);
  for (const k of [...headers.keys()]) if (k.startsWith("x-relay-")) headers.delete(k);
  const auth = /^Bearer\s+(\S+)$/i.exec(request.headers.get("Authorization") ?? "");
  let id: string;
  if (auth) {
    const parsed = parseToken(auth[1]);
    if (!parsed || parsed.kind !== "msd") return new Response("bad device token", { status: 401 });
    id = parsed.device;
    headers.set("x-relay-token", auth[1]);
  } else {
    if (!(await directory(env).allowRegister(clientIp(request)))) {
      return new Response("too many new devices from this address; try again later", { status: 429 });
    }
    id = randomHex(16);
    headers.set("x-relay-register", "1");
  }
  headers.set("x-relay-device", id);
  return device(env, id).fetch(new Request(request.url, { method: "GET", headers }));
}

function home(base: string): Response {
  const body =
    `Meadow Sculpt connector relay.\n\nAdd ${base}/mcp as a custom connector in Claude, then enter the code Meadow Sculpt shows.\n\n` +
    `Help: ${base}/help\nPrivacy: ${base}/privacy\n`;
  return new Response(body, { headers: { "Content-Type": "text/plain; charset=utf-8" } });
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    const base = origin(request, env);
    if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: CORS });
    switch (url.pathname) {
      case "/":
        return home(base);
      case "/help":
        return request.method === "GET" || request.method === "HEAD" ? helpPage(base) : json({ error: "method_not_allowed" }, 405);
      case "/privacy":
        return request.method === "GET" || request.method === "HEAD" ? privacyPage(base) : json({ error: "method_not_allowed" }, 405);
      case "/icon.png":
      case "/favicon.ico":
        return iconPng();
      case "/icon.svg":
        return iconSvg();
      case "/.well-known/oauth-protected-resource":
      case "/.well-known/oauth-protected-resource/mcp":
        return json(protectedResource(base));
      case "/.well-known/oauth-authorization-server":
        return json(authorizationServer(base));
      case "/register":
        return request.method === "POST" ? register(request, env) : json({ error: "method_not_allowed" }, 405);
      case "/authorize":
        if (request.method === "GET") return authorizeGet(request, env);
        if (request.method === "POST") return authorizePost(request, env);
        return json({ error: "method_not_allowed" }, 405);
      case "/token":
        return request.method === "POST" ? token(request, env) : json({ error: "method_not_allowed" }, 405);
      case "/revoke":
        return request.method === "POST" ? revoke(request, env) : json({ error: "method_not_allowed" }, 405);
      case "/mcp":
        return mcp(request, env);
      case "/device":
        return deviceSocket(request, env);
      default:
        return json({ error: "not_found" }, 404);
    }
  },
} satisfies ExportedHandler<Env>;
