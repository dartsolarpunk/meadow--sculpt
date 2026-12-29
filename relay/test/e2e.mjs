// End-to-end, all on this machine:
//   1. the relay under `wrangler dev` (local Miniflare, nothing deployed),
//   2. the Rust connector with its real network code acting as the app
//      (crates/oxy-connector/examples/fake_device.rs, headless tool layer),
//   3. this script as an MCP client doing what Claude does: discover from a
//      401, register (DCR), authorize with PKCE and the pairing code, get
//      tokens, initialize, list tools, call tools, refresh, and see a revoke.
//
// Run from relay/: `node test/e2e.mjs` (builds the Rust example first).
// `node test/e2e.mjs --tls` serves the relay over https with a throwaway
// certificate authority, so the device's wss:// path (rustls, ring, webpki)
// is what connects.
// `node test/e2e.mjs --app` plays the device with the real app instead: the
// Editor and the Claude panel's tool layer (oxy-app's claude_remote live test).

import { spawn, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { Agent, fetch as undiciFetch } from "undici";

const ROOT = resolve(import.meta.dirname, "..", "..");
const PORT = 8790 + Math.floor(Math.random() * 100);
const TLS = process.argv.includes("--tls");
const BASE = `${TLS ? "https" : "http"}://127.0.0.1:${PORT}`;
let fetch = globalThis.fetch;

/** A throwaway CA and a 127.0.0.1 certificate it signed (TLS mode). */
function makeCerts(dir) {
  const run = (args) => {
    const r = spawnSync("openssl", args, { cwd: dir, stdio: "pipe" });
    if (r.status !== 0) throw new Error(`openssl ${args[0]} failed: ${r.stderr}`);
  };
  run(["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "1", "-subj", "/CN=meadow e2e CA", "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign"]);
  run(["req", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-keyout", "key.pem", "-out", "leaf.csr", "-subj", "/CN=127.0.0.1"]);
  writeFileSync(join(dir, "ext.cnf"), "subjectAltName=IP:127.0.0.1,DNS:localhost\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n");
  run(["x509", "-req", "-in", "leaf.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-out", "cert.pem", "-days", "1", "-extfile", "ext.cnf"]);
  return { ca: join(dir, "ca.pem"), cert: join(dir, "cert.pem"), key: join(dir, "key.pem") };
}
const REDIRECT = "http://localhost:53682/callback"; // what Claude Code sends
const APP = process.argv.includes("--app");
const children = [];
let step = 0;

function ok(cond, what) {
  if (!cond) throw new Error(`FAILED: ${what}`);
  console.log(`  ✓ ${++step}. ${what}`);
}

function cleanup() {
  for (const c of children) c.kill("SIGTERM");
}
process.on("exit", cleanup);

function lines(child, label) {
  const queue = [];
  const waiters = [];
  createInterface({ input: child.stdout }).on("line", (line) => {
    if (process.env.E2E_VERBOSE) console.log(`[${label}] ${line}`);
    const w = waiters.findIndex((x) => x.re.test(line));
    if (w >= 0) waiters.splice(w, 1)[0].resolve(line);
    else queue.push(line);
  });
  child.stderr.on("data", (d) => process.env.E2E_VERBOSE && process.stderr.write(`[${label}] ${d}`));
  return (re, ms = 60000) => {
    const i = queue.findIndex((l) => re.test(l));
    if (i >= 0) return Promise.resolve(queue.splice(i, 1)[0]);
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`${label}: timed out waiting for ${re}`)), ms);
      waiters.push({ re, resolve: (l) => (clearTimeout(timer), resolve(l)) });
    });
  };
}

const b64url = (buf) => buf.toString("base64").replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");

async function rpc(token, body) {
  const res = await fetch(`${BASE}/mcp`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
      "MCP-Protocol-Version": "2025-11-25",
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: JSON.stringify(body),
  });
  const text = await res.text();
  return { status: res.status, headers: res.headers, json: text ? JSON.parse(text) : null };
}

async function main() {
  const appTest = ["test", "-p", "oxy-app", "--features", "connector", "--lib", "claude_remote::tests::live_relay"];
  console.log(APP ? "Building the app's live relay test (oxy-app, connector feature)…" : "Building the Rust device (oxy-connector, network feature)…");
  const build = APP
    ? spawnSync("cargo", [...appTest, "--no-run"], { cwd: ROOT, stdio: "inherit" })
    : spawnSync("cargo", ["build", "-p", "oxy-connector", "--features", "network", "--example", "fake_device"], {
        cwd: ROOT,
        stdio: "inherit",
      });
  if (build.status !== 0) throw new Error("cargo build failed");

  console.log(`Starting the relay locally on ${BASE} (wrangler dev)…`);
  const certs = TLS ? makeCerts(mkdtempSync(join(tmpdir(), "meadow-e2e-tls-"))) : null;
  if (certs) {
    const dispatcher = new Agent({ connect: { ca: readFileSync(certs.ca) } });
    fetch = (url, init = {}) => undiciFetch(url, { ...init, dispatcher });
  }
  const tlsArgs = certs ? ["--local-protocol", "https", "--https-key-path", certs.key, "--https-cert-path", certs.cert] : [];
  const relay = spawn("npx", ["wrangler", "dev", "--ip", "127.0.0.1", "--port", String(PORT), "--local", ...tlsArgs], {
    cwd: resolve(import.meta.dirname, ".."),
    env: { ...process.env, WRANGLER_SEND_METRICS: "false", WRANGLER_HIDE_BANNER: "true", NO_COLOR: "1" },
  });
  children.push(relay);
  const relayOut = lines(relay, "relay");
  await relayOut(/Ready on/i, 120000);
  ok(true, `relay running under wrangler dev (${TLS ? "https, test CA" : "http"})`);

  const state = mkdtempSync(join(tmpdir(), "meadow-e2e-"));
  const device = APP
    ? spawn("cargo", [...appTest, "--", "--ignored", "--nocapture", "--exact"], {
        cwd: ROOT,
        env: { ...process.env, MEADOW_E2E_RELAY: BASE },
      })
    : spawn(join(ROOT, "target", "debug", "examples", "fake_device"), [BASE, state], {
        cwd: ROOT,
        env: { ...process.env, ...(certs ? { MEADOW_E2E_CA: certs.ca } : {}) },
      });
  children.push(device);
  const deviceOut = lines(device, APP ? "app" : "device");
  if (!APP) await deviceOut(/^STATE Online/);
  const code = (await deviceOut(/^PAIRING /, 180000)).split(" ")[1];
  ok(/^[A-Z2-9]{4}-[A-Z2-9]{4}$/.test(code), `${APP ? "the app" : "device"} registered over the WebSocket and shows pairing code ${code}`);

  // --- Discovery, the way Claude does it -----------------------------------
  const first = await rpc(null, { jsonrpc: "2.0", id: 0, method: "initialize", params: {} });
  const challenge = first.headers.get("www-authenticate") ?? "";
  const prmUrl = /resource_metadata="([^"]+)"/.exec(challenge)?.[1];
  ok(first.status === 401 && prmUrl === `${BASE}/.well-known/oauth-protected-resource`, "401 points to protected resource metadata");
  const prm = await (await fetch(prmUrl)).json();
  ok(prm.resource === `${BASE}/mcp` && prm.authorization_servers[0] === BASE, "protected resource metadata names the relay");
  const as = await (await fetch(`${prm.authorization_servers[0]}/.well-known/oauth-authorization-server`)).json();
  ok(as.code_challenge_methods_supported.includes("S256") && as.registration_endpoint, "authorization server metadata (PKCE S256, DCR)");

  const reg = await fetch(as.registration_endpoint, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ client_name: "Claude Code (e2e)", redirect_uris: ["http://localhost/callback"], token_endpoint_auth_method: "none" }),
  });
  const client = await reg.json();
  ok(reg.status === 201 && client.client_id.startsWith("mcc_"), "dynamic client registration");

  // --- Authorize with PKCE + the pairing code -------------------------------
  const verifier = b64url(randomBytes(32));
  const pkce = b64url(createHash("sha256").update(verifier).digest());
  const params = {
    response_type: "code",
    client_id: client.client_id,
    redirect_uri: REDIRECT,
    code_challenge: pkce,
    code_challenge_method: "S256",
    state: "e2e-state",
    scope: "meadow",
    resource: `${BASE}/mcp`,
  };
  const page = await fetch(`${as.authorization_endpoint}?${new URLSearchParams(params)}`);
  const html = await page.text();
  ok(page.status === 200 && html.includes("localhost") && html.includes("pairing_code"), "consent page asks for the code and names the redirect host");
  const wrong = await fetch(as.authorization_endpoint, {
    method: "POST",
    body: new URLSearchParams({ ...params, pairing_code: "AAAA-AAAA", action: "allow" }),
    redirect: "manual",
  });
  ok(wrong.status === 400, "a wrong pairing code is refused");
  const allow = await fetch(as.authorization_endpoint, {
    method: "POST",
    body: new URLSearchParams({ ...params, pairing_code: code.toLowerCase(), action: "allow" }),
    redirect: "manual",
  });
  const location = new URL(allow.headers.get("location"));
  ok(allow.status === 302 && location.origin === "http://localhost:53682" && location.searchParams.get("state") === "e2e-state", "the right code redirects back with an authorization code");

  const tokenRes = await fetch(as.token_endpoint, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({
      grant_type: "authorization_code",
      code: location.searchParams.get("code"),
      redirect_uri: REDIRECT,
      client_id: client.client_id,
      code_verifier: verifier,
      resource: `${BASE}/mcp`,
    }),
  });
  const tokens = await tokenRes.json();
  ok(tokenRes.status === 200 && tokens.access_token && tokens.refresh_token && tokens.expires_in === 3600, "tokens issued (1 h access + refresh)");
  if (!APP) {
    await deviceOut(/^GRANTS 1/);
    ok(true, "the app sees one paired Claude app");
  }

  // --- MCP over the relay to the device --------------------------------------
  const init = await rpc(tokens.access_token, {
    jsonrpc: "2.0",
    id: 1,
    method: "initialize",
    params: { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "e2e", version: "1" } },
  });
  ok(init.json.result.protocolVersion === "2025-11-25" && init.json.result.serverInfo.name === "meadow-sculpt", "initialize");
  ok((await rpc(tokens.access_token, { jsonrpc: "2.0", method: "notifications/initialized" })).status === 202, "notifications/initialized → 202");
  const list = await rpc(tokens.access_token, { jsonrpc: "2.0", id: 2, method: "tools/list" });
  const names = list.json.result.tools.map((t) => t.name);
  if (APP) {
    ok(names.includes("run_command") && names.includes("scene_summary") && !names.includes("get_geometry"), `tools/list is the Claude panel's set (${names.length} tools, no raw geometry)`);
    const summary = await rpc(tokens.access_token, { jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "scene_summary", arguments: {} } });
    ok(!summary.json.result.isError && summary.json.result.content[0].text.includes("pieces"), "scene_summary ran in the app's editor");
    const snap = await rpc(tokens.access_token, { jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "view_snapshot", arguments: {} } });
    ok(snap.json.result.isError && snap.json.result.content[0].text.includes("Share view"), "view_snapshot is refused while Share view is off");
    const cube = await rpc(tokens.access_token, { jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: "add_primitive", arguments: { kind: "cube" } } });
    ok(!cube.json.result.isError, `add_primitive in the app: ${cube.json.result.content[0].text.split("\n")[0]}`);
    const edit = await deviceOut(/^APP-EDIT /);
    ok(edit.includes("Claude: "), `the app's undo history has "${edit.slice(9)}"`);
    await new Promise((r) => device.on("exit", (code) => r(code)));
    console.log(`\nEnd-to-end with the app: all ${step} checks passed.`);
    return;
  }
  ok(names.includes("list_pieces") && names.includes("stroke") && names.length > 20, `tools/list came from the device (${names.length} tools)`);
  const before = await rpc(tokens.access_token, { jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "list_pieces", arguments: {} } });
  ok(!before.json.result.isError && before.json.result.content[0].text.includes("Sphere"), "tools/call list_pieces ran in the app");
  await deviceOut(/^CALL list_pieces/);
  const add = await rpc(tokens.access_token, { jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "add_primitive", arguments: { kind: "cube" } } });
  ok(!add.json.result.isError, `tools/call add_primitive: ${add.json.result.content[0].text.split("\n")[0]}`);
  const after = await rpc(tokens.access_token, { jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: "list_pieces", arguments: {} } });
  const piecesText = after.json.result.content[0].text;
  ok(piecesText.includes("Cube") && piecesText.includes("Sphere"), "the cube is in the scene next to the sphere");
  const bad = await rpc(tokens.access_token, { jsonrpc: "2.0", id: 6, method: "tools/call", params: { name: "add_primitive", arguments: {} } });
  ok(bad.json.result.isError === true, "an invalid call comes back as a tool error");

  // --- Refresh rotation -------------------------------------------------------
  const refresh = await fetch(as.token_endpoint, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({ grant_type: "refresh_token", refresh_token: tokens.refresh_token, client_id: client.client_id }),
  });
  const renewed = await refresh.json();
  ok(refresh.status === 200 && renewed.refresh_token !== tokens.refresh_token, "refresh token rotated");
  ok((await rpc(tokens.access_token, { jsonrpc: "2.0", id: 7, method: "ping" })).status === 401, "old access token no longer works");
  ok((await rpc(renewed.access_token, { jsonrpc: "2.0", id: 8, method: "ping" })).status === 200, "new access token works");

  // --- The app revokes --------------------------------------------------------
  device.stdin.write("revoke\n");
  await deviceOut(/^GRANTS 0/);
  ok((await rpc(renewed.access_token, { jsonrpc: "2.0", id: 9, method: "ping" })).status === 401, "revoking in the app ends Claude's access at once");

  // --- Offline ---------------------------------------------------------------
  device.stdin.write("pair\n");
  const code2 = (await deviceOut(/^PAIRING /)).split(" ")[1];
  const allow2 = await fetch(as.authorization_endpoint, {
    method: "POST",
    body: new URLSearchParams({ ...params, pairing_code: code2, action: "allow" }),
    redirect: "manual",
  });
  const tok2 = await (
    await fetch(as.token_endpoint, {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({
        grant_type: "authorization_code",
        code: new URL(allow2.headers.get("location")).searchParams.get("code"),
        redirect_uri: REDIRECT,
        client_id: client.client_id,
        code_verifier: verifier,
      }),
    })
  ).json();
  device.stdin.write("quit\n");
  await new Promise((r) => device.on("exit", r));
  await new Promise((r) => setTimeout(r, 300));
  const offline = await rpc(tok2.access_token, { jsonrpc: "2.0", id: 10, method: "tools/call", params: { name: "list_pieces" } });
  ok(offline.json.result.isError && offline.json.result.content[0].text.includes("isn't connected"), "with the app closed, calls say Meadow Sculpt isn't connected");

  console.log(`\nEnd-to-end: all ${step} checks passed.`);
}

main()
  .then(() => {
    cleanup();
    process.exit(0);
  })
  .catch((e) => {
    console.error(e);
    cleanup();
    process.exit(1);
  });
