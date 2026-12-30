// The relay's public pages: /help, /privacy and the app icon. They are served
// by the Worker itself so the address people add in Claude also carries its
// own documentation and privacy policy, with nothing fetched from elsewhere.
//
// The privacy page states what this code actually does. When the relay's
// storage or forwarding changes, change the page in the same commit (the
// numbers below come from the same constants the code uses).

import { ACCESS_TTL_MS, CALL_TIMEOUT_MS, CODE_TTL_MS, IDLE_FORGET_MS, MAX_GRANTS, REFRESH_TTL_MS } from "./device";
import { PAIRING_TTL_MS, WINDOW_MS } from "./directory";
import { ICON_PNG_BASE64, ICON_SVG } from "./icon";
import { pageHeaders, pageHtml } from "./page";
import { escapeHtml } from "./util";

export const PRIVACY_UPDATED = "30 December 2026";
export const ISSUES_URL = "https://github.com/dartsolarpunk/meadow--sculpt/issues";
export const SOURCE_URL = "https://github.com/dartsolarpunk/meadow--sculpt/tree/main/relay";

const PAGE_CACHE = "public, max-age=600";
const minutes = (ms: number) => Math.round(ms / 60000);
const days = (ms: number) => Math.round(ms / 86400000);

function page(title: string, body: string): Response {
  return new Response(pageHtml(title, body, "doc"), { headers: pageHeaders("", PAGE_CACHE) });
}

const BRAND = (h1: string) =>
  `<div class="brand"><img src="/icon.png" alt="" width="56" height="56"><h1>${h1}</h1></div>`;

export function helpPage(base: string): Response {
  const mcp = escapeHtml(`${base}/mcp`);
  return page(
    "Meadow Sculpt for Claude: help",
    `${BRAND("Meadow Sculpt for Claude")}
<p>This connector lets your own Claude (claude.ai, the Claude desktop and mobile apps, or Claude Code) work in
<b>Meadow Sculpt</b>, the sculpting app, on your own device: look at the scene, sculpt, change pieces, run the
app's commands and export. Meadow Sculpt connects out to this relay; your Claude connects to it with a
pairing code that only your device shows. There is no Meadow Sculpt account.</p>

<h2>1. Turn it on in Meadow Sculpt</h2>
<ol>
<li>In Meadow Sculpt, tap <b>Claude</b> at the top (or in the main menu), then <b>Connect my Claude account</b>.</li>
<li>Tick <b>Let my Claude work in Meadow Sculpt</b>. If <b>Relay address</b> under <b>Good to know</b> is empty,
enter <code>${escapeHtml(base)}</code>.</li>
<li>When the status says it is online, tap <b>Get a code</b>. The code lasts
${minutes(PAIRING_TTL_MS)} minutes and works once.</li>
</ol>

<h2>2. Add the connector in Claude</h2>
<ul>
<li><b>claude.ai, Claude desktop or mobile:</b> Customize &rsaquo; Connectors &rsaquo; <b>Add custom connector</b>.
Name: Meadow Sculpt. URL: <code>${mcp}</code>. Leave the advanced OAuth fields empty. Choose <b>Connect</b>.
(On a Team or Enterprise plan, an owner may have to allow custom connectors first.)</li>
<li><b>Claude Code:</b> <code>claude mcp add --transport http meadow-sculpt ${mcp}</code>, then run
<code>/mcp</code>, pick meadow-sculpt and choose Authenticate.</li>
</ul>

<h2>3. Enter the code</h2>
<p>A page on this relay asks for the code. It shows where access will be sent: <code>claude.ai</code> for the
Claude apps, or <code>localhost</code> for Claude Code on your computer. Type the code from Meadow Sculpt
(case, spaces and the dash don't matter) and choose <b>Connect</b>. Then turn the connector on in a chat and ask,
for example, &ldquo;What's in my Meadow Sculpt scene?&rdquo;. Each Claude app pairs on its own, with a new code
(up to ${MAX_GRANTS} per device). Keep Meadow Sculpt on screen while Claude works: on one tablet, put the two apps
side by side (split screen).</p>

<h2>What Claude can do</h2>
<ul>
<li>Read the scene: pieces, brush, symmetry, physics settings, running operations, recent undo steps, and a
feed of what is happening.</li>
<li>Sculpt strokes, pick and set brushes, symmetry and masks; add shapes; move, rotate, scale, rename, show,
hide, duplicate or delete pieces; remesh, decimate and subdivide; set up and bake cloth and hair physics;
aim the camera; undo and redo.</li>
<li>Run the app's own commands and menu items, and open, save, import or export files by their path on your
device.</li>
<li>Every change Claude makes is one undo step labelled <b>Claude:</b>, so you can see and undo it. Claude can't
use commands that need a file chooser, open web pages or your file manager, copy to the clipboard, or run or
install plugins.</li>
</ul>

<h2>Letting Claude see the model</h2>
<p>Claude sees a picture of the viewport only while <b>Let Claude see the model</b> is on in the Claude panel. It
is off every time the app starts, and a badge shows in the viewport while it is on. With it off, Claude works
from the scene description and the activity feed.</p>

<h2>Stop or disconnect</h2>
<ul>
<li><b>Disconnect every Claude</b> in Meadow Sculpt ends every pairing at once. <b>Forget this device</b>
removes the device from the relay entirely. Unticking the switch disconnects until you tick it again.</li>
<li>In Claude, remove or turn off the connector in Customize &rsaquo; Connectors.</li>
</ul>

<h2>Troubleshooting</h2>
<ul>
<li><b>&ldquo;Meadow Sculpt isn't connected right now&rdquo;</b>, or Claude only sees a
<i>Meadow Sculpt connection status</i> tool: the app is closed, asleep, or the switch is off. Open Meadow Sculpt,
check the Claude panel says <i>Connected</i>, then start a new chat (Claude reads the tool list when a chat
starts).</li>
<li><b>&ldquo;That code doesn't match&rdquo; or &ldquo;has expired&rdquo;:</b> codes work once and for
${minutes(PAIRING_TTL_MS)} minutes. Get a new one in the app and try again.</li>
<li><b>&ldquo;Too many tries&rdquo;:</b> wait ${minutes(WINDOW_MS)} minutes.</li>
<li><b>&ldquo;Meadow Sculpt didn't answer in time&rdquo;:</b> the app took longer than ${Math.round(CALL_TIMEOUT_MS / 1000)} seconds,
or went to sleep during the call. Long jobs (remesh, bakes) keep running; ask Claude to check the activity feed.</li>
<li><b>Claude can't see the viewport:</b> turn on <b>Let Claude see the model</b>.</li>
<li><b>Claude asks you to connect again:</b> the pairing was ended in the app, or it went unused for
${days(REFRESH_TTL_MS)} days. Connect again with a new code.</li>
<li><b>The app keeps saying it is retrying:</b> check the device is online and the Relay address is
<code>${escapeHtml(base)}</code>.</li>
</ul>

<p>Privacy: see <a href="/privacy">what the relay keeps</a> (no content, no logs). Questions and problems:
<a href="${ISSUES_URL}">Meadow Sculpt issues on GitHub</a>. The relay's source code is
<a href="${SOURCE_URL}">public</a>.</p>`,
  );
}

export function privacyPage(base: string): Response {
  return page(
    "Meadow Sculpt: privacy policy",
    `${BRAND("Meadow Sculpt privacy policy")}
<p><small>For the Meadow Sculpt app and its Claude connector at <code>${escapeHtml(base)}</code>. Last updated
${PRIVACY_UPDATED}.</small></p>
<p>Meadow Sculpt is made by DART Meadow (Radical Deepscale LLC). You don't need an account, and your sculpts stay
on your device. The app shows no ads and has no analytics, no trackers and no automatic crash reports. It uses the
internet only for the two optional Claude features below, which are off until you turn them on, and for web pages
you choose to open from its menus.</p>

<h2>What stays on your device</h2>
<ul>
<li><b>Your work:</b> projects and exports, in the Meadow Sculpt folder in Documents or in the app's own storage.
We never receive them. They are yours to copy or delete; files in Documents stay when you uninstall.</li>
<li><b>Settings, recovery files and a log</b>, in the app's own storage. Uninstalling deletes them. If you use
Android's backup, Google may keep a copy of this storage in your Google account under Google's privacy policy; your
Anthropic API key and the connector's secret token are left out of that backup.</li>
<li><b>Your Anthropic API key</b>, if you save one, in its own file that other apps can't read. <b>Remove</b> in the
Claude panel deletes it.</li>
</ul>

<h2>The Claude panel (optional)</h2>
<p>If you tick <b>Let Claude use the internet</b> and save your own Anthropic API key, the app sends your messages to
Anthropic over an encrypted connection, with what Claude needs to help: a description of the scene (such as piece
names, settings and recent steps), the results of what it does in the app, and a picture of the viewport only while
<b>Let Claude see the model</b> is on. This goes straight from your device to Anthropic under your own Anthropic account
and Anthropic's privacy policy. It doesn't pass through us. Untick the box to stop.</p>

<h2>Reporting a bug or buying the app</h2>
<p><b>Report a bug</b> and <b>Send feedback</b> open a public GitHub form in your browser with the app version filled in
(and, for a bug, your system and graphics chip). Nothing is sent unless you submit it. If you buy the app on Google
Play, Google handles the payment under its own privacy policy; we see order records such as the order number, price and
country, not your card.</p>

<h2>The Claude connector (optional)</h2>
<p>If you turn on <b>Let my Claude work in Meadow Sculpt</b>, the app connects to our relay, which passes messages
between Meadow Sculpt on your device and the Claude app you pair. The relay has no user accounts, sets no cookies, runs
no analytics or trackers, and keeps no logs. Its source code is <a href="${SOURCE_URL}">public</a>, so you can check
what follows. The rest of this page is about the relay.</p>

<h2>What passes through but is never kept</h2>
<p>Claude's tool calls and Meadow Sculpt's answers: the instructions Claude sends, scene descriptions, file paths,
and viewport pictures (sent only while you have <b>Let Claude see the model</b> on). The relay holds each call in
memory only until the app answers (at most ${Math.round(CALL_TIMEOUT_MS / 1000)} seconds), then passes it on and
forgets it. It never writes them to storage or to a log, and never reads your Claude conversations. The relay
decrypts this traffic to pass it between the two connections (Claude needs the answers in plain form), so it
could technically see it in transit; it is built not to keep or use it.</p>

<h2>What is stored, and for how long</h2>
<ul>
<li><b>Your device:</b> a random device id, a SHA-256 hash of the device's secret token, and when it was first
connected. Kept until you choose <b>Forget this device</b>. A device that never paired with Claude and stays away
${days(IDLE_FORGET_MS)} days is removed automatically.</li>
<li><b>Each Claude app you pair</b> (up to ${MAX_GRANTS} per device): SHA-256 hashes of its access and refresh tokens,
their expiry times, when it was paired, and the client record Claude registered (its name, such as
&ldquo;Claude&rdquo;, and its return address, such as claude.ai). Access tokens last ${minutes(ACCESS_TTL_MS)} minutes
and refresh tokens ${days(REFRESH_TTL_MS)} days, renewed while in use. Kept until you choose <b>Disconnect
every Claude</b> or <b>Forget this device</b>, until a newer pairing replaces the oldest, or until the relay sees an
expired or reused token. Only hashes are stored, so the stored data can't be used to call your device.</li>
<li><b>Sign-in steps in progress:</b> the pairing code your device shows, linked to the device id. It works for
${minutes(PAIRING_TTL_MS)} minutes and is deleted when used or replaced, or at the next clean-up after it expires; and a one-time authorization code hash with the sign-in details
Claude sent (return address, PKCE challenge), usable for ${Math.round(CODE_TTL_MS / 1000)} seconds and deleted when used
(an unused one stays, unusable, until the device is forgotten).</li>
<li><b>Abuse limits:</b> to stop code guessing, the relay counts pairing attempts and new devices per IP address
in ${minutes(WINDOW_MS)}-minute windows (the address and a number). Old windows are deleted at the next clean-up,
which runs whenever a device asks for a pairing code.</li>
<li>A random key the relay uses to sign the client ids it gives Claude. It is not about you.</li>
</ul>
<p>Nothing is used for advertising, profiling, training or any purpose other than connecting your device to your
Claude. Nothing is sold, and nothing is shared beyond the two companies below.</p>

<h2>Other companies involved</h2>
<ul>
<li><b>Cloudflare</b> hosts the relay (Workers and Durable Objects) and stores the records above. As the network
provider it handles each connection (for example your IP address) under its own privacy policy. The relay's
request logging at Cloudflare is turned off; the operator can watch live request lines (method, address, status)
while troubleshooting, and these are not saved.</li>
<li><b>Anthropic</b>: what Meadow Sculpt returns goes to your own Claude account, under Anthropic's privacy
policy and your Claude settings. The relay is not run by Anthropic.</li>
</ul>

<h2>Your choices and deleting your data</h2>
<ul>
<li>Both Claude features are off until you turn them on in Meadow Sculpt, and you can untick them at any time.</li>
<li><b>Disconnect every Claude</b> (Meadow Sculpt &rsaquo; Claude &rsaquo; Connect my Claude account) deletes every pairing
record for your device at once.</li>
<li><b>Forget this device</b> deletes everything the relay holds for your device: its record, pairings, codes.
Do this before uninstalling if you want nothing left behind; without it, the device's token hash and pairing
records stay, but stop working after ${days(REFRESH_TTL_MS)} days without use.</li>
<li>Removing the connector in Claude (Customize &rsaquo; Connectors) stops Claude using it. The pairing record
then stays at the relay until you use one of the options above.</li>
<li>For anything else, or to ask what is held, contact us below. Because there are no accounts, we can only find
records your device can identify, so the options in the app are the quickest way.</li>
</ul>

<h2>Children</h2>
<p>Meadow Sculpt is a tool for artists and is not aimed at children under 13.</p>

<h2>Changes</h2>
<p>If this policy changes, this page will show the new date.</p>

<h2>Contact</h2>
<p>DART Meadow (Radical Deepscale LLC): <a href="${ISSUES_URL}">Meadow Sculpt issues on GitHub</a>.
Please don't post private details in a public issue.</p>`,
  );
}

let pngBytes: Uint8Array | null = null;

/** Base64 to bytes: the runtime's native decoder where it has one, else a plain loop. */
export function decodeBase64(text: string): Uint8Array {
  const native = (Uint8Array as unknown as { fromBase64?: (s: string) => Uint8Array }).fromBase64;
  if (native) return native(text);
  const bin = atob(text);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

/** The app icon. Decoded once per isolate, on first use (not at startup). */
export function iconPng(): Response {
  pngBytes ??= decodeBase64(ICON_PNG_BASE64);
  return new Response(pngBytes, {
    headers: {
      "Content-Type": "image/png",
      "Cache-Control": "public, max-age=86400",
      "X-Content-Type-Options": "nosniff",
      "Access-Control-Allow-Origin": "*",
    },
  });
}

export function iconSvg(): Response {
  return new Response(ICON_SVG, {
    headers: {
      "Content-Type": "image/svg+xml",
      "Cache-Control": "public, max-age=86400",
      "X-Content-Type-Options": "nosniff",
      "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'",
      "Access-Control-Allow-Origin": "*",
    },
  });
}
