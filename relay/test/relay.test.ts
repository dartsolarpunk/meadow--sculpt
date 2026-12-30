// Relay tests, run inside the Workers runtime (Miniflare) by
// @cloudflare/vitest-plugin. A fake device holds the WebSocket the app
// would; a fake Claude does the OAuth flow and calls tools.

import { SELF, env } from "cloudflare:test";
import { afterEach, describe, expect, it } from "vitest";
import { base64url, normalizeCode, parseToken, pkceMatches, redirectAllowed, redirectMatches } from "../src/util";

const BASE = "https://relay.test";
let ipCounter = 0;
/** Storage is shared between tests: give each request its own address so rate limits stay per test. */
const freshIp = () => `10.${(++ipCounter >> 8) & 255}.${ipCounter & 255}.1`;
const CALLBACK = "https://claude.ai/api/mcp/auth_callback";

const sockets: WebSocket[] = [];
afterEach(() => {
  for (const ws of sockets.splice(0)) {
    try {
      ws.close(1000, "test done");
    } catch {
      /* closed */
    }
  }
});

/** A stand-in for the app: answers forwarded calls with `answer`. */
class FakeDevice {
  ws!: WebSocket;
  inbox: any[] = [];
  waiters: ((m: any) => void)[] = [];
  token = "";
  answer: (body: any) => any = (body) => ({ jsonrpc: "2.0", id: body.id, result: { tools: [{ name: "scene_summary" }] } });
  calls: any[] = [];

  static async connect(token?: string, ip = freshIp()): Promise<FakeDevice> {
    const d = new FakeDevice();
    const headers: Record<string, string> = { Upgrade: "websocket", "CF-Connecting-IP": ip };
    if (token) headers.Authorization = `Bearer ${token}`;
    const res = await SELF.fetch(`${BASE}/device`, { headers });
    expect(res.status).toBe(101);
    d.ws = res.webSocket!;
    sockets.push(d.ws);
    d.ws.accept();
    d.ws.addEventListener("message", (e) => {
      const m = JSON.parse(e.data as string);
      if (m.t === "call") {
        d.calls.push(m.body);
        d.ws.send(JSON.stringify({ t: "reply", cid: m.cid, body: d.answer(m.body) }));
        return;
      }
      const w = d.waiters.shift();
      if (w) w(m);
      else d.inbox.push(m);
    });
    if (!token) {
      const reg = await d.next();
      expect(reg.t).toBe("registered");
      d.token = reg.device_token;
    } else {
      d.token = token;
    }
    const hello = await d.next();
    expect(hello.t).toBe("hello");
    return d;
  }

  next(): Promise<any> {
    const m = this.inbox.shift();
    if (m) return Promise.resolve(m);
    return new Promise((resolve) => this.waiters.push(resolve));
  }

  async pairingCode(): Promise<string> {
    this.ws.send(JSON.stringify({ t: "pair" }));
    const m = await this.next();
    expect(m.t).toBe("pairing");
    expect(m.code).toMatch(/^[A-Z2-9]{4}-[A-Z2-9]{4}$/);
    return m.code;
  }
}

async function pkce() {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  const verifier = base64url(bytes);
  const challenge = base64url(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier))));
  return { verifier, challenge };
}

async function registerClient(redirect = CALLBACK): Promise<string> {
  const res = await SELF.fetch(`${BASE}/register`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ client_name: "Claude", redirect_uris: [redirect], token_endpoint_auth_method: "none" }),
  });
  expect(res.status).toBe(201);
  return ((await res.json()) as any).client_id;
}

function authParams(client: string, challenge: string, redirect = CALLBACK) {
  return {
    response_type: "code",
    client_id: client,
    redirect_uri: redirect,
    code_challenge: challenge,
    code_challenge_method: "S256",
    state: "st4te",
    scope: "meadow",
    resource: `${BASE}/mcp`,
  };
}

async function submitCode(params: Record<string, string>, code: string, ip = freshIp()): Promise<Response> {
  const form = new URLSearchParams({ ...params, pairing_code: code, action: "allow" });
  return SELF.fetch(`${BASE}/authorize`, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded", "CF-Connecting-IP": ip },
    body: form,
    redirect: "manual",
  });
}

async function tokenRequest(fields: Record<string, string>): Promise<Response> {
  return SELF.fetch(`${BASE}/token`, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams(fields),
  });
}

/** Device + client + completed OAuth flow. */
async function paired(redirect = CALLBACK) {
  const device = await FakeDevice.connect();
  const code = await device.pairingCode();
  const client = await registerClient(redirect);
  const { verifier, challenge } = await pkce();
  const params = authParams(client, challenge, redirect);
  const res = await submitCode(params, code.toLowerCase().replace("-", " "));
  expect(res.status).toBe(302);
  const location = new URL(res.headers.get("Location")!);
  expect(location.searchParams.get("state")).toBe("st4te");
  expect(location.searchParams.get("iss")).toBe(BASE);
  const authCode = location.searchParams.get("code")!;
  const tok = await tokenRequest({
    grant_type: "authorization_code",
    code: authCode,
    redirect_uri: redirect,
    client_id: client,
    code_verifier: verifier,
    resource: `${BASE}/mcp`,
  });
  expect(tok.status).toBe(200);
  const tokens = (await tok.json()) as any;
  const grants = await device.next();
  expect(grants).toEqual({ t: "grants", count: 1 });
  return { device, client, tokens, authCode, verifier, params };
}

async function rpc(token: string | null, body: unknown): Promise<Response> {
  const headers: Record<string, string> = { "Content-Type": "application/json", Accept: "application/json, text/event-stream" };
  if (token) headers.Authorization = `Bearer ${token}`;
  return SELF.fetch(`${BASE}/mcp`, { method: "POST", headers, body: JSON.stringify(body) });
}

describe("helpers", () => {
  it("checks PKCE S256 per RFC 7636 appendix B", async () => {
    expect(await pkceMatches("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")).toBe(true);
    expect(await pkceMatches("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cX")).toBe(false);
    expect(await pkceMatches("short", "x")).toBe(false);
  });

  it("allows Claude's callback and loopback redirects only", () => {
    expect(redirectAllowed(CALLBACK, [])).toBe(true);
    expect(redirectAllowed("http://localhost:3118/callback", [])).toBe(true);
    expect(redirectAllowed("http://127.0.0.1/callback", [])).toBe(true);
    expect(redirectAllowed("https://evil.example/cb", [])).toBe(false);
    expect(redirectAllowed("https://evil.example/cb", ["https://evil.example/cb"])).toBe(true);
    expect(redirectAllowed("http://claude.ai/api/mcp/auth_callback", [])).toBe(false);
    expect(redirectMatches(["http://localhost/callback"], "http://localhost:5555/callback")).toBe(true);
    expect(redirectMatches(["http://localhost/callback"], "http://localhost:5555/other")).toBe(false);
    expect(redirectMatches([CALLBACK], CALLBACK + "x")).toBe(false);
  });

  it("parses token shapes and normalises typed codes", () => {
    expect(parseToken("msa_" + "a".repeat(32) + "_" + "b".repeat(16) + "_" + "c".repeat(64))?.kind).toBe("msa");
    expect(parseToken("msa_xyz")).toBeNull();
    expect(normalizeCode(" abcd-efgh ")).toBe("ABCDEFGH");
  });
});

describe("discovery", () => {
  it("serves protected resource and authorization server metadata", async () => {
    const pr = (await (await SELF.fetch(`${BASE}/.well-known/oauth-protected-resource`)).json()) as any;
    expect(pr.resource).toBe(`${BASE}/mcp`);
    expect(pr.authorization_servers).toEqual([BASE]);
    const pr2 = (await (await SELF.fetch(`${BASE}/.well-known/oauth-protected-resource/mcp`)).json()) as any;
    expect(pr2).toEqual(pr);
    const as = (await (await SELF.fetch(`${BASE}/.well-known/oauth-authorization-server`)).json()) as any;
    expect(as.issuer).toBe(BASE);
    expect(as.code_challenge_methods_supported).toEqual(["S256"]);
    expect(as.token_endpoint_auth_methods_supported).toContain("none");
    expect(as.registration_endpoint).toBe(`${BASE}/register`);
    expect(as.scopes_supported).toContain("offline_access");
  });

  it("answers an unauthenticated MCP call with 401 and a resource_metadata pointer", async () => {
    const res = await rpc(null, { jsonrpc: "2.0", id: 1, method: "initialize", params: {} });
    expect(res.status).toBe(401);
    const h = res.headers.get("WWW-Authenticate")!;
    expect(h).toContain(`resource_metadata="${BASE}/.well-known/oauth-protected-resource"`);
    expect(h).toContain('scope="meadow"');
    const bad = await rpc("msa_garbage", { jsonrpc: "2.0", id: 1, method: "ping" });
    expect(bad.status).toBe(401);
    expect(bad.headers.get("WWW-Authenticate")).toContain('error="invalid_token"');
  });
});

describe("dynamic client registration", () => {
  it("issues signed client ids and refuses unknown redirect hosts", async () => {
    const id = await registerClient();
    expect(id).toMatch(/^mcc_/);
    const loop = await registerClient("http://localhost/callback");
    expect(loop).toMatch(/^mcc_/);
    const evil = await SELF.fetch(`${BASE}/register`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ redirect_uris: ["https://evil.example/cb"] }),
    });
    expect(evil.status).toBe(400);
    expect(((await evil.json()) as any).error).toBe("invalid_redirect_uri");
    // A tampered id is not accepted at /authorize.
    const { challenge } = await pkce();
    const tampered = id.slice(0, -2) + (id.endsWith("AA") ? "BB" : "AA");
    const page = await SELF.fetch(`${BASE}/authorize?${new URLSearchParams(authParams(tampered, challenge))}`);
    expect(page.status).toBe(400);
    expect(await page.text()).toContain("unknown client");
  });
});

describe("pairing and OAuth", () => {
  it("shows a consent page naming where access goes", async () => {
    const client = await registerClient();
    const { challenge } = await pkce();
    const res = await SELF.fetch(`${BASE}/authorize?${new URLSearchParams(authParams(client, challenge))}`);
    expect(res.status).toBe(200);
    const html = await res.text();
    expect(html).toContain("claude.ai");
    expect(html).toContain("pairing_code");
    expect(res.headers.get("Content-Security-Policy")).toContain("frame-ancestors 'none'");
    expect(res.headers.get("Content-Security-Policy")).toContain("form-action 'self' https://claude.ai");
    // A redirect the client didn't register is shown as an error, never followed.
    const other = await SELF.fetch(
      `${BASE}/authorize?${new URLSearchParams(authParams(client, challenge, "http://localhost:9/callback"))}`,
    );
    expect(other.status).toBe(400);
    // Plain (non-S256) PKCE goes back to the client as an OAuth error.
    const plain = await SELF.fetch(
      `${BASE}/authorize?${new URLSearchParams({ ...authParams(client, challenge), code_challenge_method: "plain" })}`,
      { redirect: "manual" },
    );
    expect(plain.status).toBe(302);
    expect(new URL(plain.headers.get("Location")!).searchParams.get("error")).toBe("invalid_request");
  });

  it("binds the grant to the paired device, checks PKCE, and uses codes once", async () => {
    const device = await FakeDevice.connect();
    const code = await device.pairingCode();
    const client = await registerClient();
    const { verifier, challenge } = await pkce();
    const params = authParams(client, challenge);
    const wrong = await submitCode(params, "ZZZZ-ZZZZ");
    expect(wrong.status).toBe(400);
    expect(await wrong.text()).toContain("That code doesn&#39;t match");
    const ok = await submitCode(params, code);
    expect(ok.status).toBe(302);
    const authCode = new URL(ok.headers.get("Location")!).searchParams.get("code")!;
    // The pairing code is single use.
    expect((await submitCode(params, code)).status).toBe(400);
    const fields = { grant_type: "authorization_code", code: authCode, redirect_uri: CALLBACK, client_id: client };
    const badVerifier = await tokenRequest({ ...fields, code_verifier: "x".repeat(43) });
    expect(badVerifier.status).toBe(400);
    expect(((await badVerifier.json()) as any).error).toBe("invalid_grant");
    // A failed exchange burns the code too.
    const again = await tokenRequest({ ...fields, code_verifier: verifier });
    expect(((await again.json()) as any).error).toBe("invalid_grant");
  });

  it("refuses a code exchanged by another client or for another resource", async () => {
    const device = await FakeDevice.connect();
    const client = await registerClient();
    const other = await registerClient();
    const { verifier, challenge } = await pkce();
    const params = authParams(client, challenge);
    let res = await submitCode(params, await device.pairingCode());
    let authCode = new URL(res.headers.get("Location")!).searchParams.get("code")!;
    let tok = await tokenRequest({ grant_type: "authorization_code", code: authCode, redirect_uri: CALLBACK, client_id: other, code_verifier: verifier });
    expect(((await tok.json()) as any).error).toBe("invalid_grant");
    res = await submitCode(params, await device.pairingCode());
    authCode = new URL(res.headers.get("Location")!).searchParams.get("code")!;
    tok = await tokenRequest({
      grant_type: "authorization_code",
      code: authCode,
      redirect_uri: CALLBACK,
      client_id: client,
      code_verifier: verifier,
      resource: "https://elsewhere.test/mcp",
    });
    expect(((await tok.json()) as any).error).toBe("invalid_target");
  });

  it("rate-limits pairing attempts per address", async () => {
    const client = await registerClient();
    const { challenge } = await pkce();
    const params = authParams(client, challenge);
    for (let i = 0; i < 10; i++) expect((await submitCode(params, "AAAA-AAAA", "10.9.9.9")).status).toBe(400);
    expect((await submitCode(params, "AAAA-AAAA", "10.9.9.9")).status).toBe(429);
    expect((await submitCode(params, "AAAA-AAAA", "10.9.9.8")).status).toBe(400);
  });

  it("expires pairing codes after ten minutes", async () => {
    const dir = env.DIRECTORY.get(env.DIRECTORY.idFromName("directory"));
    const { code } = await dir.pair("f".repeat(32));
    const late = await dir.claim(code, "10.1.1.1", Date.now() + 11 * 60 * 1000);
    expect(late).toEqual({ ok: false, error: "expired" });
  });

  it("rotates refresh tokens and ends the grant when an old one is replayed", async () => {
    const { client, tokens } = await paired();
    const r1 = await tokenRequest({ grant_type: "refresh_token", refresh_token: tokens.refresh_token, client_id: client });
    expect(r1.status).toBe(200);
    const t1 = (await r1.json()) as any;
    expect(t1.refresh_token).not.toBe(tokens.refresh_token);
    expect((await rpc(t1.access_token, { jsonrpc: "2.0", id: 1, method: "ping" })).status).toBe(200);
    // The old access token stopped working when it was refreshed.
    expect((await rpc(tokens.access_token, { jsonrpc: "2.0", id: 1, method: "ping" })).status).toBe(401);
    // Replaying the used refresh token ends the whole grant.
    const replay = await tokenRequest({ grant_type: "refresh_token", refresh_token: tokens.refresh_token, client_id: client });
    expect(((await replay.json()) as any).error).toBe("invalid_grant");
    expect((await rpc(t1.access_token, { jsonrpc: "2.0", id: 1, method: "ping" })).status).toBe(401);
  });

  it("works for Claude Code's loopback redirect on any port", async () => {
    const { tokens } = await paired("http://localhost/callback");
    expect(tokens.token_type).toBe("Bearer");
    expect(tokens.expires_in).toBe(3600);
  });
});

describe("MCP forwarding", () => {
  it("initializes locally and forwards tools to the device, images included", async () => {
    const { device, tokens } = await paired();
    const init = await rpc(tokens.access_token, {
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
      params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "claude-ai" } },
    });
    const ir = (await init.json()) as any;
    expect(ir.result.protocolVersion).toBe("2025-06-18");
    expect(ir.result.capabilities.tools).toBeDefined();
    const note = await rpc(tokens.access_token, { jsonrpc: "2.0", method: "notifications/initialized" });
    expect(note.status).toBe(202);
    const list = (await (await rpc(tokens.access_token, { jsonrpc: "2.0", id: "a", method: "tools/list" })).json()) as any;
    expect(list).toEqual({ jsonrpc: "2.0", id: "a", result: { tools: [{ name: "scene_summary" }] } });
    device.answer = (body) => ({
      jsonrpc: "2.0",
      id: 999, // the relay restores Claude's id whatever the app says
      result: {
        content: [
          { type: "text", text: `ran ${body.params.name}` },
          { type: "image", data: "iVBORw0KGgo=", mimeType: "image/png" },
        ],
        isError: false,
      },
    });
    const call = (await (
      await rpc(tokens.access_token, { jsonrpc: "2.0", id: 7, method: "tools/call", params: { name: "view_snapshot", arguments: {} } })
    ).json()) as any;
    expect(call.id).toBe(7);
    expect(call.result.content[0].text).toBe("ran view_snapshot");
    expect(call.result.content[1]).toEqual({ type: "image", data: "iVBORw0KGgo=", mimeType: "image/png" });
    expect(device.calls.map((c) => c.method)).toEqual(["tools/list", "tools/call"]);
    // Unknown methods are answered by the relay, not forwarded.
    const unknown = (await (await rpc(tokens.access_token, { jsonrpc: "2.0", id: 8, method: "resources/list" })).json()) as any;
    expect(unknown.error.code).toBe(-32601);
    expect(device.calls).toHaveLength(2);
  });

  it("says the app isn't open when the device is offline", async () => {
    const { device, tokens } = await paired();
    device.ws.close(1000, "bye");
    await new Promise((r) => setTimeout(r, 50));
    const list = (await (await rpc(tokens.access_token, { jsonrpc: "2.0", id: 1, method: "tools/list" })).json()) as any;
    expect(list.result.tools.map((t: any) => t.name)).toEqual(["meadow_status"]);
    const call = (await (
      await rpc(tokens.access_token, { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "scene_summary" } })
    ).json()) as any;
    expect(call.result.isError).toBe(true);
    expect(call.result.content[0].text).toContain("isn't connected");
    // The status tool is answered by the relay, as a normal result.
    const status = (await (
      await rpc(tokens.access_token, { jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "meadow_status", arguments: {} } })
    ).json()) as any;
    expect(status.result.isError).toBe(false);
    expect(status.result.content[0].text).toContain("isn't connected right now");
    // The app comes back with its saved token and the grant still works.
    const back = await FakeDevice.connect(device.token);
    const online = (await (
      await rpc(tokens.access_token, { jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: "meadow_status", arguments: {} } })
    ).json()) as any;
    expect(online.result).toEqual({ content: [{ type: "text", text: "Meadow Sculpt is open and connected." }], isError: false });
    const again = (await (await rpc(tokens.access_token, { jsonrpc: "2.0", id: 3, method: "tools/list" })).json()) as any;
    expect(again.result.tools[0].name).toBe("scene_summary");
    expect(back.calls).toHaveLength(1);
  });

  it("ends every grant when the app revokes, and forgets the device on request", async () => {
    const { device, tokens } = await paired();
    device.ws.send(JSON.stringify({ t: "revoke" }));
    expect(await device.next()).toEqual({ t: "grants", count: 0 });
    expect((await rpc(tokens.access_token, { jsonrpc: "2.0", id: 1, method: "ping" })).status).toBe(401);
    device.ws.send(JSON.stringify({ t: "forget" }));
    await new Promise((r) => setTimeout(r, 50));
    const res = await SELF.fetch(`${BASE}/device`, { headers: { Upgrade: "websocket", Authorization: `Bearer ${device.token}` } });
    expect(res.status).toBe(401);
  });

  it("rejects a wrong device token and lets only one app hold a device", async () => {
    const device = await FakeDevice.connect();
    const forged = device.token.slice(0, -4) + "0000";
    const res = await SELF.fetch(`${BASE}/device`, { headers: { Upgrade: "websocket", Authorization: `Bearer ${forged}` } });
    expect(res.status).toBe(401);
    const closed = new Promise<number>((resolve) => device.ws.addEventListener("close", (e) => resolve(e.code)));
    await FakeDevice.connect(device.token);
    expect(await closed).toBe(4000);
  });

  it("revokes a grant through the RFC 7009 endpoint", async () => {
    const { tokens } = await paired();
    const res = await SELF.fetch(`${BASE}/revoke`, {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ token: tokens.refresh_token }),
    });
    expect(res.status).toBe(200);
    expect((await rpc(tokens.access_token, { jsonrpc: "2.0", id: 1, method: "ping" })).status).toBe(401);
  });

  it("rate-limits new device registrations per address", async () => {
    for (let i = 0; i < 5; i++) await FakeDevice.connect(undefined, "10.7.7.7");
    const res = await SELF.fetch(`${BASE}/device`, { headers: { Upgrade: "websocket", "CF-Connecting-IP": "10.7.7.7" } });
    expect(res.status).toBe(429);
  });
});

describe("public pages", () => {
  const SECURITY = ["X-Frame-Options", "Referrer-Policy", "X-Content-Type-Options"];

  async function signInPage(): Promise<Response> {
    const client = await registerClient();
    const { challenge } = await pkce();
    return SELF.fetch(`${BASE}/authorize?${new URLSearchParams(authParams(client, challenge))}`);
  }

  function expectSafeHtml(res: Response, html: string, signIn: Response) {
    expect(res.status).toBe(200);
    expect(res.headers.get("Content-Type")).toBe("text/html; charset=utf-8");
    expect(res.headers.get("Set-Cookie")).toBeNull();
    for (const h of SECURITY) expect(res.headers.get(h), h).toBe(signIn.headers.get(h));
    const csp = res.headers.get("Content-Security-Policy")!;
    for (const d of ["default-src 'none'", "frame-ancestors 'none'", "base-uri 'none'", "img-src 'self'"]) expect(csp).toContain(d);
    expect(csp).not.toContain("script-src");
    expect(csp).not.toContain("form-action"); // no forms on these pages
    // Self-contained: no scripts, nothing loaded from another host, links to each other.
    expect(html).not.toMatch(/<script/i);
    expect(html).not.toMatch(/src="https?:/i);
    expect(html).toContain('href="/help"');
    expect(html).toContain('href="/privacy"');
    expect(html).toContain('src="/icon.png"');
  }

  it("serves /help with the pairing steps for this relay's own address", async () => {
    const signIn = await signInPage();
    const res = await SELF.fetch(`${BASE}/help`);
    const html = await res.text();
    expectSafeHtml(res, html, signIn);
    expect(html).toContain(`<code>${BASE}/mcp</code>`);
    expect(html).toContain(`claude mcp add --transport http meadow-sculpt ${BASE}/mcp`);
    expect(html).toContain("Add custom connector");
    expect(html).toContain("Let my Claude work in Meadow Sculpt");
    expect(html).toContain("Connect my Claude account");
    expect(html).toContain("Let Claude see the model");
    expect(html).toContain("Meadow Sculpt isn't connected right now");
    expect((await SELF.fetch(`${BASE}/help`, { method: "POST" })).status).toBe(405);
  });

  it("serves /privacy describing what is stored, how to delete it, and a contact", async () => {
    const signIn = await signInPage();
    const res = await SELF.fetch(`${BASE}/privacy`);
    const html = await res.text();
    expectSafeHtml(res, html, signIn);
    for (const s of [
      "SHA-256",
      "no cookies",
      "no analytics",
      "keeps no logs",
      "Let Claude see the model",
      "Disconnect every Claude",
      "Forget this device",
      "IP address",
      "60 minutes",
      "30 days",
      "Cloudflare",
      "Anthropic",
      "https://github.com/dartsolarpunk/meadow--sculpt/issues",
      // The whole app, not only the relay (Google Play links here).
      "your sculpts stay",
      "no ads",
      "Let Claude use the internet",
      "Anthropic API key",
      "Android's backup",
    ]) {
      expect(html, s).toContain(s);
    }
  });

  it("links help and privacy from the sign-in page", async () => {
    const html = await (await signInPage()).text();
    expect(html).toContain('<a href="/help">Help</a>');
    expect(html).toContain('<a href="/privacy">Privacy</a>');
  });

  it("serves the app icon as PNG and SVG", async () => {
    const png = await SELF.fetch(`${BASE}/icon.png`);
    expect(png.status).toBe(200);
    expect(png.headers.get("Content-Type")).toBe("image/png");
    expect(png.headers.get("X-Content-Type-Options")).toBe("nosniff");
    expect(png.headers.get("Set-Cookie")).toBeNull();
    const bytes = new Uint8Array(await png.arrayBuffer());
    expect([...bytes.slice(0, 8)]).toEqual([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    // IHDR: 512 x 512.
    const view = new DataView(bytes.buffer);
    expect([view.getUint32(16), view.getUint32(20)]).toEqual([512, 512]);
    const svg = await SELF.fetch(`${BASE}/icon.svg`);
    expect(svg.headers.get("Content-Type")).toBe("image/svg+xml");
    expect(svg.headers.get("Content-Security-Policy")).toContain("default-src 'none'");
    const text = await svg.text();
    expect(text.startsWith("<svg")).toBe(true);
    expect(text).not.toMatch(/<script/i);
  });

  it("points the OAuth metadata at the relay's own help and privacy pages", async () => {
    const pr = (await (await SELF.fetch(`${BASE}/.well-known/oauth-protected-resource/mcp`)).json()) as any;
    expect(pr.resource_documentation).toBe(`${BASE}/help`);
    expect(pr.resource_policy_uri).toBe(`${BASE}/privacy`);
    const as = (await (await SELF.fetch(`${BASE}/.well-known/oauth-authorization-server`)).json()) as any;
    expect(as.service_documentation).toBe(`${BASE}/help`);
    expect(as.op_policy_uri).toBe(`${BASE}/privacy`);
  });
});
