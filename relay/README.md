# Meadow Sculpt connector relay

Lets people control Meadow Sculpt from their own Claude (claude.ai, the
Claude desktop and mobile apps, Claude Code) by adding it as a custom
connector. The app dials out to this relay over a WebSocket; Claude talks
MCP (Streamable HTTP, OAuth 2.1) to it; the relay pairs the two with a code
the app shows and forwards tool calls. It stores only token hashes and
pairing records, and logs nothing.

Design, security notes, the full deploy guide and the free-tier limits:
[RFC 0092 §6](../docs/rfcs/0092-claude-connector.md#6-remote-connector-meadow-sculpt-in-the-claude-apps-connector-list).

## Deploy (Cloudflare Workers Free plan)

```sh
npm install          # dev tools only
npx wrangler login   # your own Cloudflare account
npx wrangler deploy  # prints https://meadow-sculpt-relay.<you>.workers.dev
```

Then in Meadow Sculpt: Tools › Claude… › Claude app, paste that address,
tick the switch. In Claude: Settings › Connectors › Add custom connector,
URL `https://meadow-sculpt-relay.<you>.workers.dev/mcp`, and type the code
the app shows. In Claude Code:
`claude mcp add --transport http meadow-sculpt https://meadow-sculpt-relay.<you>.workers.dev/mcp`.

## Test

```sh
npm test                 # 19 tests in the Workers runtime (Miniflare)
npx tsc --noEmit         # types
node test/e2e.mjs        # wrangler dev + the Rust connector + an MCP client doing OAuth
node test/e2e.mjs --tls  # the same over https with a throwaway CA (exercises wss:// in Rust)
node test/e2e.mjs --app  # the real app's tool layer as the device
```

The end-to-end script needs Rust (it builds `oxy-connector`'s
`fake_device` example or `oxy-app`'s live test) and, for `--tls`, `openssl`.

## Files

- `src/index.ts`: routing, OAuth endpoints, metadata, MCP entry
- `src/device.ts`: `DeviceRelay` Durable Object (socket, grants, forwarding)
- `src/directory.ts`: `Directory` Durable Object (pairing codes, rate limits, client-id key)
- `src/mcp.ts`: JSON-RPC handling
- `src/page.ts`: the pairing (consent) page
- `src/util.ts`: hashing, PKCE, token shapes, redirect rules
