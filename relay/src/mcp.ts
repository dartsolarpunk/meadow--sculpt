// The MCP side of the relay (Streamable HTTP, plain JSON responses).
//
// The relay answers `initialize` and `ping` itself, so Claude can connect
// even while the tablet is asleep, and forwards `tools/list` and
// `tools/call` to the app. While the app is away, `tools/list` offers one
// status tool that says so, and a call answers with a tool error in words.

export const PROTOCOL_VERSIONS = ["2025-11-25", "2025-06-18", "2025-03-26"];
export const MAX_REQUEST_BYTES = 1024 * 1024;

export type RpcMessage = { jsonrpc?: string; id?: unknown; method?: string; params?: Record<string, unknown> };

// Factual only: what the server is and how its tools behave (Claude's
// connector directory rejects text that tells Claude how to behave).
const INSTRUCTIONS =
  "Meadow Sculpt is a sculpting app running on the user's own device; these tools act on the scene open in it. " +
  "scene_summary describes the scene and activity lists what has happened since a cursor. " +
  "Typed tools cover sculpting, pieces, physics, camera and files; list_commands/run_command and " +
  "list_menus/run_menu reach every command and menu item. " +
  "view_snapshot works only while the user has 'Let Claude see the model' on. " +
  "Every change is one undo step labelled 'Claude:' that the user can undo. " +
  "While the app isn't connected, only meadow_status is listed and other tools return an error saying so.";

const OFFLINE_TEXT =
  "Meadow Sculpt isn't connected right now. Ask the user to open Meadow Sculpt on their device and turn on " +
  "Claude > Connect to Claude (remote); the tools appear once it is connected (start a new chat if they don't).";

const STATUS_TOOL = {
  name: "meadow_status",
  title: "Meadow Sculpt connection status",
  description: "Says whether Meadow Sculpt is open and connected. Shown only while the app is away.",
  inputSchema: { type: "object", properties: {}, additionalProperties: false },
  annotations: { title: "Meadow Sculpt connection status", readOnlyHint: true, destructiveHint: false, openWorldHint: false },
};

function result(id: unknown, value: unknown) {
  return { jsonrpc: "2.0", id, result: value };
}

function error(id: unknown, code: number, message: string) {
  return { jsonrpc: "2.0", id: id ?? null, error: { code, message } };
}

type Forward = (msg: RpcMessage) => Promise<unknown>;
type Online = () => boolean;

const ONLINE_TEXT = "Meadow Sculpt is open and connected.";

/** One JSON-RPC message; `null` for a notification or a response. */
async function handleOne(msg: unknown, forward: Forward, online: Online): Promise<unknown | null> {
  if (typeof msg !== "object" || msg === null || Array.isArray(msg)) return error(null, -32600, "invalid request");
  const m = msg as RpcMessage;
  const hasId = m.id !== undefined && m.id !== null;
  if (typeof m.method !== "string") {
    // A response to a server request (we never send any) or garbage.
    return hasId && !("result" in m || "error" in m) ? error(m.id, -32600, "missing method") : null;
  }
  if (!hasId) return null; // notifications: initialized, cancelled, ...
  switch (m.method) {
    case "initialize": {
      const asked = m.params?.protocolVersion;
      const version = typeof asked === "string" && PROTOCOL_VERSIONS.includes(asked) ? asked : PROTOCOL_VERSIONS[0];
      return result(m.id, {
        protocolVersion: version,
        capabilities: { tools: { listChanged: false } },
        serverInfo: { name: "meadow-sculpt", title: "Meadow Sculpt", version: "1.0.0" },
        instructions: INSTRUCTIONS,
      });
    }
    case "ping":
      return result(m.id, {});
    case "tools/call":
      // The status tool is the relay's own: answered here, as a normal result
      // whether or not the app is connected (a chat may still list it after
      // the app came back).
      if (m.params?.name === STATUS_TOOL.name) {
        return result(m.id, { content: [{ type: "text", text: online() ? ONLINE_TEXT : OFFLINE_TEXT }], isError: false });
      }
    // falls through
    case "tools/list": {
      const reply = (await forward({ jsonrpc: "2.0", id: m.id, method: m.method, params: m.params ?? {} })) as
        | Record<string, unknown>
        | null;
      if (!reply || typeof reply !== "object" || "__relayOffline" in reply || "__relayError" in reply) {
        const why = reply && "__relayError" in reply ? String(reply.__relayError) : OFFLINE_TEXT;
        if (m.method === "tools/list") return result(m.id, { tools: [STATUS_TOOL] });
        return result(m.id, { content: [{ type: "text", text: why }], isError: true });
      }
      // The app's answer, with Claude's own id (never trust the app's).
      if ("error" in reply) return { jsonrpc: "2.0", id: m.id, error: reply.error };
      return { jsonrpc: "2.0", id: m.id, result: reply.result ?? {} };
    }
    default:
      return error(m.id, -32601, `method not found: ${m.method}`);
  }
}

/** A Streamable HTTP POST body: status and JSON to answer with. */
export async function handleRpc(
  body: string,
  forward: Forward,
  online: Online = () => true,
): Promise<{ status: number; body: string }> {
  if (body.length > MAX_REQUEST_BYTES) return { status: 413, body: JSON.stringify(error(null, -32600, "request too large")) };
  let value: unknown;
  try {
    value = JSON.parse(body);
  } catch {
    return { status: 400, body: JSON.stringify(error(null, -32700, "parse error")) };
  }
  if (Array.isArray(value)) {
    const out = [];
    for (const msg of value) {
      const r = await handleOne(msg, forward, online);
      if (r) out.push(r);
    }
    return out.length ? { status: 200, body: JSON.stringify(out) } : { status: 202, body: "" };
  }
  const r = await handleOne(value, forward, online);
  return r ? { status: 200, body: JSON.stringify(r) } : { status: 202, body: "" };
}
