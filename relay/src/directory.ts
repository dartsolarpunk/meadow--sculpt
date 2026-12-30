// The Directory: one Durable Object for the whole relay. It holds what can't
// be keyed by device: live pairing codes (code -> device), the key that signs
// OAuth client ids, and rate-limit counters. Nothing here is user content.

import { DurableObject } from "cloudflare:workers";
import { newPairingCode, normalizeCode, randomHex } from "./util";

/** How long a pairing code shown in the app stays valid. */
export const PAIRING_TTL_MS = 10 * 60 * 1000;
/** Pairing attempts (right or wrong) one address may make per window. */
export const PAIR_ATTEMPTS_PER_IP = 10;
/** Wrong codes the whole relay accepts per window before pausing pairing. */
export const PAIR_MISSES_GLOBAL = 500;
/** New devices one address may register per window. */
export const REGISTRATIONS_PER_IP = 5;
export const WINDOW_MS = 10 * 60 * 1000;

interface CodeRecord {
  device: string;
  expires: number;
}

export type ClaimResult = { ok: true; device: string } | { ok: false; error: "rate_limited" | "bad_code" | "expired" };

export class Directory extends DurableObject {
  /** The HMAC key for stateless OAuth client ids, made on first use. */
  async clientKey(): Promise<string> {
    let key = await this.ctx.storage.get<string>("client_key");
    if (!key) {
      key = randomHex(32);
      await this.ctx.storage.put("client_key", key);
    }
    return key;
  }

  /** A fresh code for `device`; any earlier code for it stops working. */
  async pair(device: string, now = Date.now()): Promise<{ code: string; expiresIn: number }> {
    await this.purge(now);
    const old = await this.ctx.storage.get<string>(`devcode:${device}`);
    if (old) await this.ctx.storage.delete(`code:${old}`);
    let code = newPairingCode();
    while (await this.ctx.storage.get(`code:${code}`)) code = newPairingCode();
    await this.ctx.storage.put<CodeRecord>(`code:${code}`, { device, expires: now + PAIRING_TTL_MS });
    await this.ctx.storage.put(`devcode:${device}`, code);
    return { code, expiresIn: PAIRING_TTL_MS / 1000 };
  }

  /** The device stopped pairing or was removed: drop its code. */
  async unpair(device: string): Promise<void> {
    const old = await this.ctx.storage.get<string>(`devcode:${device}`);
    if (old) await this.ctx.storage.delete([`code:${old}`, `devcode:${device}`]);
  }

  /**
   * The consent page: the user typed a code. Counts against the caller's
   * address whether or not it matches, and a match uses the code up.
   */
  async claim(typed: string, ip: string, now = Date.now()): Promise<ClaimResult> {
    const window = Math.floor(now / WINDOW_MS);
    const ipKey = `rl:pair:${window}:${ip}`;
    const missKey = `rl:miss:${window}`;
    const tries = (await this.ctx.storage.get<number>(ipKey)) ?? 0;
    const misses = (await this.ctx.storage.get<number>(missKey)) ?? 0;
    if (tries >= PAIR_ATTEMPTS_PER_IP || misses >= PAIR_MISSES_GLOBAL) return { ok: false, error: "rate_limited" };
    await this.ctx.storage.put(ipKey, tries + 1);
    const code = normalizeCode(typed);
    const rec = /^[A-Z0-9]{8}$/.test(code) ? await this.ctx.storage.get<CodeRecord>(`code:${code}`) : undefined;
    if (!rec) {
      await this.ctx.storage.put(missKey, misses + 1);
      return { ok: false, error: "bad_code" };
    }
    await this.ctx.storage.delete([`code:${code}`, `devcode:${rec.device}`]);
    if (rec.expires < now) return { ok: false, error: "expired" };
    return { ok: true, device: rec.device };
  }

  /** Whether `ip` may register another device now (and count it). */
  async allowRegister(ip: string, now = Date.now()): Promise<boolean> {
    const key = `rl:reg:${Math.floor(now / WINDOW_MS)}:${ip}`;
    const n = (await this.ctx.storage.get<number>(key)) ?? 0;
    if (n >= REGISTRATIONS_PER_IP) return false;
    await this.ctx.storage.put(key, n + 1);
    return true;
  }

  /** Drop expired codes and old rate-limit windows. */
  private async purge(now: number): Promise<void> {
    const window = Math.floor(now / WINDOW_MS);
    const stale: string[] = [];
    for (const [k, v] of await this.ctx.storage.list<unknown>({ prefix: "code:" })) {
      if ((v as CodeRecord).expires < now) stale.push(k, `devcode:${(v as CodeRecord).device}`);
    }
    for (const k of (await this.ctx.storage.list({ prefix: "rl:" })).keys()) {
      const w = Number(k.split(":")[2]);
      if (w < window) stale.push(k);
    }
    for (let i = 0; i < stale.length; i += 128) await this.ctx.storage.delete(stale.slice(i, i + 128));
  }
}
