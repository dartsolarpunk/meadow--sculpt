// Small helpers shared by the Worker and the Durable Objects: randomness,
// hashing, encodings, and the redirect URI policy.
//
// Secrets the relay hands out (device tokens, OAuth codes, access and refresh
// tokens) are stored only as SHA-256 hashes, so what is stored can't be used
// to call anything.

const enc = new TextEncoder();

export function randomHex(bytes: number): string {
  const b = new Uint8Array(bytes);
  crypto.getRandomValues(b);
  return hex(b);
}

export function hex(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) s += b.toString(16).padStart(2, "0");
  return s;
}

export async function sha256Hex(text: string): Promise<string> {
  return hex(new Uint8Array(await crypto.subtle.digest("SHA-256", enc.encode(text))));
}

export function base64url(bytes: Uint8Array): string {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function base64urlDecode(text: string): Uint8Array | null {
  if (!/^[A-Za-z0-9_-]*$/.test(text)) return null;
  const pad = text.length % 4 === 0 ? "" : "=".repeat(4 - (text.length % 4));
  try {
    const bin = atob(text.replace(/-/g, "+").replace(/_/g, "/") + pad);
    return Uint8Array.from(bin, (c) => c.charCodeAt(0));
  } catch {
    return null;
  }
}

/** Constant-time string comparison (both are hashes or MACs of fixed length). */
export function safeEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}

/** PKCE S256 (RFC 7636 §4.6): BASE64URL(SHA256(verifier)) == challenge. */
export async function pkceMatches(verifier: string, challenge: string): Promise<boolean> {
  if (!/^[A-Za-z0-9\-._~]{43,128}$/.test(verifier)) return false;
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", enc.encode(verifier)));
  return safeEqual(base64url(digest), challenge);
}

export async function hmac(keyHex: string, message: string): Promise<string> {
  const keyBytes = new Uint8Array(keyHex.match(/../g)!.map((h) => parseInt(h, 16)));
  const key = await crypto.subtle.importKey("raw", keyBytes, { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return base64url(new Uint8Array(await crypto.subtle.sign("HMAC", key, enc.encode(message))));
}

/** No 0/O, 1/I/L: read off a tablet screen and typed on another device. */
export const CODE_ALPHABET = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";

/** An 8-character pairing code, without modulo bias. */
export function newPairingCode(): string {
  let out = "";
  const limit = 256 - (256 % CODE_ALPHABET.length);
  while (out.length < 8) {
    const b = new Uint8Array(16);
    crypto.getRandomValues(b);
    for (const x of b) {
      if (x < limit && out.length < 8) out += CODE_ALPHABET[x % CODE_ALPHABET.length];
    }
  }
  return out;
}

/** What the user typed, as stored: upper case, no spaces or dashes. */
export function normalizeCode(typed: string): string {
  return typed.toUpperCase().replace(/[\s-]/g, "");
}

// ---------------------------------------------------------------------------
// Token shapes. Every secret carries the device id (and, for grants, the
// grant id) in clear so the Worker can route it to the right Durable Object
// without any global lookup; the random tail is what is hashed and checked.

export type TokenKind = "msd" | "msc" | "msa" | "msr";

export interface ParsedToken {
  kind: TokenKind;
  device: string;
  item: string; // grant or code id ("" for device tokens)
  raw: string;
}

const ID = "[0-9a-f]{32}";
const SECRET = "[0-9a-f]{64}";

export function parseToken(raw: string | null | undefined): ParsedToken | null {
  if (!raw) return null;
  let m = new RegExp(`^msd_(${ID})_${SECRET}$`).exec(raw);
  if (m) return { kind: "msd", device: m[1], item: "", raw };
  m = new RegExp(`^(msc|msa|msr)_(${ID})_([0-9a-f]{16})_${SECRET}$`).exec(raw);
  if (m) return { kind: m[1] as TokenKind, device: m[2], item: m[3], raw };
  return null;
}

export function deviceToken(device: string): string {
  return `msd_${device}_${randomHex(32)}`;
}

export function itemToken(kind: "msc" | "msa" | "msr", device: string, item: string): string {
  return `${kind}_${device}_${item}_${randomHex(32)}`;
}

// ---------------------------------------------------------------------------
// Redirect URIs. Claude's hosted apps (claude.ai on the web, desktop, mobile)
// use one fixed callback; Claude Code uses an RFC 8252 loopback redirect on
// an ephemeral port, which must match whatever the port.

export const CLAUDE_CALLBACKS = ["https://claude.ai/api/mcp/auth_callback"];

export function isLoopbackRedirect(uri: string): boolean {
  let u: URL;
  try {
    u = new URL(uri);
  } catch {
    return false;
  }
  return u.protocol === "http:" && (u.hostname === "localhost" || u.hostname === "127.0.0.1" || u.hostname === "[::1]");
}

/** Whether a client may register this redirect URI. */
export function redirectAllowed(uri: string, extra: string[]): boolean {
  if (uri.length > 512 || uri.includes("#")) return false;
  if (CLAUDE_CALLBACKS.includes(uri) || extra.includes(uri)) return true;
  if (isLoopbackRedirect(uri)) {
    const u = new URL(uri);
    return u.username === "" && u.password === "";
  }
  return false;
}

/**
 * Whether `presented` matches a registered redirect: exactly, or for loopback
 * redirects with the port ignored (RFC 8252 §7.3).
 */
export function redirectMatches(registered: string[], presented: string): boolean {
  if (registered.includes(presented)) return true;
  if (!isLoopbackRedirect(presented)) return false;
  const p = new URL(presented);
  return registered.some((r) => {
    if (!isLoopbackRedirect(r)) return false;
    const u = new URL(r);
    return u.hostname === p.hostname && u.pathname === p.pathname && u.search === p.search;
  });
}

export function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}
