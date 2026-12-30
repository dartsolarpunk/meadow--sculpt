// One Durable Object per paired Meadow Sculpt device. It holds the app's
// outbound WebSocket (with the hibernation API, so an idle connection costs
// nothing), the device's OAuth grants (hashes only), and forwards Claude's
// MCP calls down the socket and the app's answers back.
//
// Nothing that passes through here (tool arguments, results, pictures) is
// stored or logged: calls live in memory until answered.

import { DurableObject } from "cloudflare:workers";
import type { Env } from "./index";
import { handleRpc, type RpcMessage } from "./mcp";
import { deviceToken, itemToken, parseToken, pkceMatches, randomHex, safeEqual, sha256Hex } from "./util";

export const ACCESS_TTL_MS = 60 * 60 * 1000;
export const REFRESH_TTL_MS = 30 * 24 * 60 * 60 * 1000;
export const CODE_TTL_MS = 60 * 1000;
export const CALL_TIMEOUT_MS = 120 * 1000;
/** Largest frame accepted from the app (a viewport snapshot fits easily). */
export const MAX_REPLY_BYTES = 8 * 1024 * 1024;
/** Grants kept per device; the oldest goes when another Claude app pairs. */
export const MAX_GRANTS = 20;
/** An unpaired device that stays offline this long is forgotten. */
export const IDLE_FORGET_MS = 30 * 24 * 60 * 60 * 1000;

interface DeviceRecord {
  id: string;
  tokenHash: string;
  created: number;
}

interface CodeRecord {
  hash: string;
  client: string;
  redirect: string;
  challenge: string;
  resource: string;
  scope: string;
  expires: number;
}

interface Grant {
  client: string;
  accessHash: string;
  accessExpires: number;
  refreshHash: string;
  /** The refresh token this one replaced: seeing it again means it leaked. */
  prevRefreshHash: string;
  refreshExpires: number;
  resource: string;
  scope: string;
  created: number;
}

export interface TokenSet {
  access_token: string;
  token_type: "Bearer";
  expires_in: number;
  refresh_token: string;
  scope: string;
}

export type OAuthResult = { ok: true; tokens: TokenSet } | { ok: false; error: string; description: string };

export interface McpReply {
  status: number;
  body: string;
}

type Waiter = { resolve: (body: unknown) => void; timer: ReturnType<typeof setTimeout> };

export class DeviceRelay extends DurableObject<Env> {
  private waiting = new Map<number, Waiter>();
  private nextCall = 1;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    // Keep-alive pings from the app are answered without waking the object.
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('{"t":"ping"}', '{"t":"pong"}'));
  }

  private socket(): WebSocket | undefined {
    return this.ctx.getWebSockets()[0];
  }

  private send(msg: unknown): boolean {
    const ws = this.socket();
    if (!ws) return false;
    try {
      ws.send(JSON.stringify(msg));
      return true;
    } catch {
      return false;
    }
  }

  private async grants(): Promise<Map<string, Grant>> {
    return this.ctx.storage.list<Grant>({ prefix: "grant:" });
  }

  private async sendGrantCount(): Promise<void> {
    this.send({ t: "grants", count: (await this.grants()).size });
  }

  // -------------------------------------------------------------------------
  // The app's socket.

  /** `GET /device` upgraded to a WebSocket, routed here by the Worker. */
  async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
      return new Response("expected a WebSocket", { status: 426 });
    }
    const id = request.headers.get("x-relay-device") ?? "";
    const register = request.headers.get("x-relay-register") === "1";
    let record = await this.ctx.storage.get<DeviceRecord>("device");
    let issued: string | undefined;
    if (register) {
      if (record) return new Response("device exists", { status: 409 });
      issued = deviceToken(id);
      record = { id, tokenHash: await sha256Hex(issued), created: Date.now() };
      await this.ctx.storage.put("device", record);
    } else {
      const presented = request.headers.get("x-relay-token") ?? "";
      if (!record || !safeEqual(record.tokenHash, await sha256Hex(presented))) {
        return new Response("unknown device or wrong token", { status: 401 });
      }
    }
    // One app per device: a new connection replaces the old one.
    for (const old of this.ctx.getWebSockets()) {
      try {
        old.close(4000, "replaced by a newer connection");
      } catch {
        /* already closed */
      }
    }
    const pair = new WebSocketPair();
    this.ctx.acceptWebSocket(pair[1]);
    await this.ctx.storage.deleteAlarm();
    if (issued) pair[1].send(JSON.stringify({ t: "registered", device: id, device_token: issued }));
    pair[1].send(JSON.stringify({ t: "hello", device: id, grants: (await this.grants()).size, protocol: 1 }));
    return new Response(null, { status: 101, webSocket: pair[0] });
  }

  async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer): Promise<void> {
    const size = typeof message === "string" ? message.length : message.byteLength;
    if (typeof message !== "string" || size > MAX_REPLY_BYTES) {
      ws.send(JSON.stringify({ t: "error", message: "frame too large or not text" }));
      return;
    }
    let msg: { t?: string; cid?: number; body?: unknown };
    try {
      msg = JSON.parse(message);
    } catch {
      ws.send(JSON.stringify({ t: "error", message: "not JSON" }));
      return;
    }
    const record = await this.ctx.storage.get<DeviceRecord>("device");
    if (!record) {
      ws.close(4001, "device removed");
      return;
    }
    switch (msg.t) {
      case "reply": {
        const w = typeof msg.cid === "number" ? this.waiting.get(msg.cid) : undefined;
        if (w) {
          this.waiting.delete(msg.cid!);
          clearTimeout(w.timer);
          w.resolve(msg.body);
        }
        return;
      }
      case "pair": {
        const { code, expiresIn } = await this.directory().pair(record.id);
        ws.send(JSON.stringify({ t: "pairing", code: `${code.slice(0, 4)}-${code.slice(4)}`, expires_in: expiresIn }));
        return;
      }
      case "unpair":
        await this.directory().unpair(record.id);
        ws.send(JSON.stringify({ t: "pairing", code: null, expires_in: 0 }));
        return;
      case "revoke": {
        const keys = [...(await this.grants()).keys()];
        if (keys.length) await this.ctx.storage.delete(keys);
        await this.sendGrantCount();
        return;
      }
      case "forget":
        await this.directory().unpair(record.id);
        this.failAll("Meadow Sculpt removed this connection");
        await this.ctx.storage.deleteAll();
        ws.close(4001, "device removed");
        return;
      case "ping":
        ws.send('{"t":"pong"}');
        return;
      default:
        ws.send(JSON.stringify({ t: "error", message: `unknown message type ${String(msg.t)}` }));
    }
  }

  async webSocketClose(ws: WebSocket, code: number): Promise<void> {
    try {
      ws.close(code === 1005 ? 1000 : code, "closing");
    } catch {
      /* already closed */
    }
    this.failAll("Meadow Sculpt disconnected");
    if ((await this.ctx.storage.get("device")) && (await this.grants()).size === 0) {
      await this.ctx.storage.setAlarm(Date.now() + IDLE_FORGET_MS);
    }
  }

  async webSocketError(ws: WebSocket): Promise<void> {
    await this.webSocketClose(ws, 1011);
  }

  /** Forget a device that never paired and stayed away. */
  async alarm(): Promise<void> {
    if (this.socket()) return;
    if ((await this.grants()).size > 0) return;
    const record = await this.ctx.storage.get<DeviceRecord>("device");
    if (record) await this.directory().unpair(record.id);
    await this.ctx.storage.deleteAll();
  }

  private directory() {
    return this.env.DIRECTORY.get(this.env.DIRECTORY.idFromName("directory"));
  }

  private failAll(message: string): void {
    for (const [cid, w] of this.waiting) {
      clearTimeout(w.timer);
      w.resolve({ __relayError: message });
      this.waiting.delete(cid);
    }
  }

  // -------------------------------------------------------------------------
  // OAuth, called by the Worker after it has checked the client id.

  /** The user typed this device's pairing code: a one-time authorization code. */
  async issueCode(p: {
    device: string;
    client: string;
    redirect: string;
    challenge: string;
    resource: string;
    scope: string;
  }): Promise<string | null> {
    if (!(await this.ctx.storage.get("device"))) return null;
    const id = randomHex(8);
    const code = itemToken("msc", p.device, id);
    await this.ctx.storage.put<CodeRecord>(`code:${id}`, {
      hash: await sha256Hex(code),
      client: p.client,
      redirect: p.redirect,
      challenge: p.challenge,
      resource: p.resource,
      scope: p.scope,
      expires: Date.now() + CODE_TTL_MS,
    });
    return code;
  }

  async exchangeCode(p: {
    code: string;
    client: string;
    redirect: string;
    verifier: string;
    resource: string | null;
  }): Promise<OAuthResult> {
    const parsed = parseToken(p.code);
    const bad = (description: string): OAuthResult => ({ ok: false, error: "invalid_grant", description });
    if (!parsed || parsed.kind !== "msc") return bad("unknown authorization code");
    const key = `code:${parsed.item}`;
    const rec = await this.ctx.storage.get<CodeRecord>(key);
    if (!rec || !safeEqual(rec.hash, await sha256Hex(p.code))) return bad("unknown authorization code");
    await this.ctx.storage.delete(key); // one use, whatever happens next
    if (rec.expires < Date.now()) return bad("authorization code expired");
    if (rec.client !== p.client) return bad("code was issued to another client");
    if (rec.redirect !== p.redirect) {
      return bad("redirect_uri differs from the authorization request");
    }
    if (p.resource !== null && p.resource !== rec.resource) return bad("resource differs from the authorization request");
    if (!(await pkceMatches(p.verifier, rec.challenge))) return bad("PKCE code_verifier does not match");
    const tokens = await this.newGrant(parsed.device, rec.client, rec.resource, rec.scope);
    await this.sendGrantCount();
    return { ok: true, tokens };
  }

  private async newGrant(device: string, client: string, resource: string, scope: string): Promise<TokenSet> {
    const grants = await this.grants();
    if (grants.size >= MAX_GRANTS) {
      const oldest = [...grants].sort((a, b) => a[1].created - b[1].created)[0];
      await this.ctx.storage.delete(oldest[0]);
    }
    const id = randomHex(8);
    const access = itemToken("msa", device, id);
    const refresh = itemToken("msr", device, id);
    const now = Date.now();
    await this.ctx.storage.put<Grant>(`grant:${id}`, {
      client,
      accessHash: await sha256Hex(access),
      accessExpires: now + ACCESS_TTL_MS,
      refreshHash: await sha256Hex(refresh),
      prevRefreshHash: "",
      refreshExpires: now + REFRESH_TTL_MS,
      resource,
      scope,
      created: now,
    });
    return tokenSet(access, refresh, scope);
  }

  /** Rotate: the presented refresh token is used up and a new pair issued. */
  async refreshGrant(p: { refresh: string; client: string; resource: string | null }): Promise<OAuthResult> {
    const bad = (description: string): OAuthResult => ({ ok: false, error: "invalid_grant", description });
    const parsed = parseToken(p.refresh);
    if (!parsed || parsed.kind !== "msr") return bad("unknown refresh token");
    const key = `grant:${parsed.item}`;
    const g = await this.ctx.storage.get<Grant>(key);
    if (!g) return bad("this connection was removed in Meadow Sculpt");
    const h = await sha256Hex(p.refresh);
    if (g.prevRefreshHash && safeEqual(g.prevRefreshHash, h)) {
      // A used refresh token came back: someone else has a copy. End the grant.
      await this.ctx.storage.delete(key);
      await this.sendGrantCount();
      return bad("refresh token reused; the connection was ended");
    }
    if (!safeEqual(g.refreshHash, h) || g.client !== p.client) return bad("unknown refresh token");
    if (g.refreshExpires < Date.now()) {
      await this.ctx.storage.delete(key);
      return bad("refresh token expired");
    }
    if (p.resource !== null && p.resource !== g.resource) return bad("resource differs from the grant");
    const access = itemToken("msa", parsed.device, parsed.item);
    const refresh = itemToken("msr", parsed.device, parsed.item);
    const now = Date.now();
    await this.ctx.storage.put<Grant>(key, {
      ...g,
      accessHash: await sha256Hex(access),
      accessExpires: now + ACCESS_TTL_MS,
      prevRefreshHash: g.refreshHash,
      refreshHash: await sha256Hex(refresh),
      refreshExpires: now + REFRESH_TTL_MS,
    });
    return { ok: true, tokens: tokenSet(access, refresh, g.scope) };
  }

  /** RFC 7009: revoking either token of a grant ends the grant. */
  async revokeToken(raw: string): Promise<void> {
    const parsed = parseToken(raw);
    if (!parsed || (parsed.kind !== "msa" && parsed.kind !== "msr")) return;
    const key = `grant:${parsed.item}`;
    const g = await this.ctx.storage.get<Grant>(key);
    if (!g) return;
    const h = await sha256Hex(raw);
    if (safeEqual(g.accessHash, h) || safeEqual(g.refreshHash, h)) {
      await this.ctx.storage.delete(key);
      await this.sendGrantCount();
    }
  }

  // -------------------------------------------------------------------------
  // MCP.

  /** Check a bearer token: it must be this device's, current, and for `resource`. */
  private async authorize(raw: string, resource: string): Promise<boolean> {
    const parsed = parseToken(raw);
    if (!parsed || parsed.kind !== "msa") return false;
    const g = await this.ctx.storage.get<Grant>(`grant:${parsed.item}`);
    if (!g || g.accessExpires < Date.now() || g.resource !== resource) return false;
    return safeEqual(g.accessHash, await sha256Hex(raw));
  }

  /**
   * Answer one MCP POST. Returned as a `Response` so a large answer (a
   * viewport picture) streams back through the Worker instead of being
   * copied, which keeps the Worker well inside the free plan's CPU time.
   * A 401 carries no body; the Worker adds the OAuth challenge.
   */
  async mcp(token: string, body: string, resource: string): Promise<Response> {
    if (!(await this.authorize(token, resource))) return new Response(null, { status: 401 });
    const reply: McpReply = await handleRpc(
      body,
      (msg) => this.forward(msg),
      () => this.socket() !== undefined,
    );
    if (reply.status === 202) return new Response(null, { status: 202 });
    return new Response(reply.body, { status: reply.status, headers: { "Content-Type": "application/json" } });
  }

  /** Send one JSON-RPC request to the app; resolves with its response. */
  private forward(msg: RpcMessage): Promise<unknown> {
    const ws = this.socket();
    if (!ws) return Promise.resolve({ __relayOffline: true });
    const cid = this.nextCall++;
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        this.waiting.delete(cid);
        resolve({ __relayError: "Meadow Sculpt didn't answer in time" });
      }, CALL_TIMEOUT_MS);
      this.waiting.set(cid, { resolve, timer });
      try {
        ws.send(JSON.stringify({ t: "call", cid, body: msg }));
      } catch {
        clearTimeout(timer);
        this.waiting.delete(cid);
        resolve({ __relayOffline: true });
      }
    });
  }
}

function tokenSet(access: string, refresh: string, scope: string): TokenSet {
  return { access_token: access, token_type: "Bearer", expires_in: ACCESS_TTL_MS / 1000, refresh_token: refresh, scope };
}
