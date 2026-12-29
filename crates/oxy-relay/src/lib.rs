//! The protocol core of the Claude connector relay (RFC 0092 §6).
//!
//! The relay lets the user's own Claude app reach Meadow Sculpt on a tablet:
//! Claude calls an HTTPS MCP endpoint with an OAuth bearer token; the app
//! keeps an outbound socket to the relay; the relay forwards each call to the
//! paired device and returns its answer. This crate is the part that decides
//! who may talk to which device, with no network code at all, so it can be
//! tested here. It is not a dependency of the app and is not deployed: the
//! relay that runs is `relay/` (a Cloudflare Worker in TypeScript), which
//! follows the same rules.
//!
//! Secrets (device tokens, access and refresh tokens) are stored only as
//! SHA-256 hashes; what the relay hands out it can't read back.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const PAIRING_TTL: Duration = Duration::from_secs(10 * 60);
pub const CODE_TTL: Duration = Duration::from_secs(60);
pub const ACCESS_TTL: Duration = Duration::from_secs(60 * 60);
/// Wrong pairing codes allowed per device before its code is void.
pub const PAIRING_ATTEMPTS: u32 = 5;
/// No 0/O, 1/I/L: read off a screen and typed on another device.
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayError {
    UnknownDevice,
    BadPairingCode,
    PairingExpired,
    BadClient,
    BadCode,
    BadVerifier,
    BadToken,
    Revoked,
    DeviceOffline,
    Random(String),
}

impl std::fmt::Display for RelayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            RelayError::UnknownDevice => "unknown device",
            RelayError::BadPairingCode => "that code doesn't match the one shown in Meadow Sculpt",
            RelayError::PairingExpired => "the pairing code expired: get a new one in Meadow Sculpt",
            RelayError::BadClient => "unknown or mismatched OAuth client",
            RelayError::BadCode => "invalid or expired authorization code",
            RelayError::BadVerifier => "PKCE verifier does not match",
            RelayError::BadToken => "invalid or expired token",
            RelayError::Revoked => "this connection was removed in Meadow Sculpt",
            RelayError::DeviceOffline => "Meadow Sculpt isn't open on the paired device",
            RelayError::Random(e) => return write!(f, "no randomness: {e}"),
        };
        f.write_str(s)
    }
}

fn random_bytes<const N: usize>() -> Result<[u8; N], RelayError> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| RelayError::Random(e.to_string()))?;
    Ok(b)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A fresh 256-bit secret, hex-encoded.
pub fn new_secret() -> Result<String, RelayError> {
    Ok(hex(&random_bytes::<32>()?))
}

fn hash(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

/// Unpadded base64url (RFC 4648 §5), for the PKCE challenge.
pub fn base64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..=chunk.len() {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// PKCE S256: `BASE64URL(SHA256(verifier)) == challenge` (RFC 7636 §4.6).
pub fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    let ok_len = (43..=128).contains(&verifier.len());
    ok_len && base64url(&Sha256::digest(verifier.as_bytes())) == challenge
}

struct Device {
    token_hash: [u8; 32],
    pairing: Option<(String, Instant, u32)>,
    online: bool,
}

struct PendingCode {
    device: u64,
    client_id: String,
    redirect_uri: String,
    challenge: String,
    expires: Instant,
}

struct Grant {
    device: u64,
    client_id: String,
    access_hash: [u8; 32],
    access_expires: Instant,
    refresh_hash: [u8; 32],
}

/// Tokens handed to Claude's OAuth client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
}

/// Everything the relay remembers. An in-memory model; a host would persist
/// devices and grants (hashes only) in its own store.
#[derive(Default)]
pub struct Relay {
    devices: HashMap<u64, Device>,
    clients: HashMap<String, Vec<String>>,
    codes: HashMap<[u8; 32], PendingCode>,
    grants: Vec<Grant>,
    next_device: u64,
}

impl Relay {
    /// The app registers: returns `(device_id, device_token)`. The token is
    /// what the app presents on its outbound socket.
    pub fn register_device(&mut self) -> Result<(u64, String), RelayError> {
        let token = new_secret()?;
        self.next_device += 1;
        let id = self.next_device;
        self.devices.insert(id, Device { token_hash: hash(&token), pairing: None, online: false });
        Ok((id, token))
    }

    /// The app's socket connects: check its token.
    pub fn device_connect(&mut self, id: u64, token: &str) -> Result<(), RelayError> {
        let d = self.devices.get_mut(&id).ok_or(RelayError::UnknownDevice)?;
        if d.token_hash != hash(token) {
            return Err(RelayError::BadToken);
        }
        d.online = true;
        Ok(())
    }

    pub fn device_disconnect(&mut self, id: u64) {
        if let Some(d) = self.devices.get_mut(&id) {
            d.online = false;
        }
    }

    /// A new one-time code for the app to show (replaces any earlier one).
    pub fn start_pairing(&mut self, id: u64, now: Instant) -> Result<String, RelayError> {
        let d = self.devices.get_mut(&id).ok_or(RelayError::UnknownDevice)?;
        let raw = random_bytes::<8>()?;
        let code: String = raw.iter().map(|b| CODE_ALPHABET[usize::from(*b) % CODE_ALPHABET.len()] as char).collect();
        d.pairing = Some((code.clone(), now + PAIRING_TTL, 0));
        Ok(code)
    }

    /// OAuth dynamic client registration: remember the redirect URIs.
    pub fn register_client(&mut self, redirect_uris: Vec<String>) -> Result<String, RelayError> {
        if redirect_uris.is_empty() || redirect_uris.iter().any(|u| !u.starts_with("https://")) {
            return Err(RelayError::BadClient);
        }
        let id = new_secret()?;
        self.clients.insert(id.clone(), redirect_uris);
        Ok(id)
    }

    /// The `/authorize` page: the user typed the code the app shows. On a
    /// match, an authorization code bound to that device is returned.
    pub fn authorize(
        &mut self,
        client_id: &str,
        redirect_uri: &str,
        challenge: &str,
        typed_code: &str,
        now: Instant,
    ) -> Result<String, RelayError> {
        if !self.clients.get(client_id).is_some_and(|uris| uris.iter().any(|u| u == redirect_uri)) {
            return Err(RelayError::BadClient);
        }
        let typed = typed_code.trim().to_ascii_uppercase().replace(['-', ' '], "");
        let mut matched = None;
        for (id, d) in &mut self.devices {
            let Some((code, expires, tries)) = &mut d.pairing else { continue };
            if *code == typed {
                if now > *expires || *tries >= PAIRING_ATTEMPTS {
                    d.pairing = None;
                    return Err(RelayError::PairingExpired);
                }
                matched = Some(*id);
                break;
            }
        }
        let Some(device) = matched else {
            // Count the miss against every live code, so guessing burns them.
            for d in self.devices.values_mut() {
                if let Some((_, _, tries)) = &mut d.pairing {
                    *tries += 1;
                }
            }
            return Err(RelayError::BadPairingCode);
        };
        if let Some(d) = self.devices.get_mut(&device) {
            d.pairing = None; // one use
        }
        let code = new_secret()?;
        self.codes.insert(
            hash(&code),
            PendingCode {
                device,
                client_id: client_id.into(),
                redirect_uri: redirect_uri.into(),
                challenge: challenge.into(),
                expires: now + CODE_TTL,
            },
        );
        Ok(code)
    }

    fn issue(&mut self, device: u64, client_id: &str, now: Instant) -> Result<Tokens, RelayError> {
        let (access, refresh) = (new_secret()?, new_secret()?);
        self.grants.push(Grant {
            device,
            client_id: client_id.into(),
            access_hash: hash(&access),
            access_expires: now + ACCESS_TTL,
            refresh_hash: hash(&refresh),
        });
        Ok(Tokens { access_token: access, refresh_token: refresh, expires_in: ACCESS_TTL.as_secs() })
    }

    /// `/token` with `grant_type=authorization_code`.
    pub fn exchange_code(
        &mut self,
        client_id: &str,
        redirect_uri: &str,
        code: &str,
        verifier: &str,
        now: Instant,
    ) -> Result<Tokens, RelayError> {
        let pending = self.codes.remove(&hash(code)).ok_or(RelayError::BadCode)?;
        if pending.expires < now || pending.client_id != client_id || pending.redirect_uri != redirect_uri {
            return Err(RelayError::BadCode);
        }
        if !pkce_matches(verifier, &pending.challenge) {
            return Err(RelayError::BadVerifier);
        }
        self.issue(pending.device, client_id, now)
    }

    /// `/token` with `grant_type=refresh_token`: the old refresh token is used up.
    pub fn refresh(&mut self, client_id: &str, refresh: &str, now: Instant) -> Result<Tokens, RelayError> {
        let h = hash(refresh);
        let i = self
            .grants
            .iter()
            .position(|g| g.refresh_hash == h && g.client_id == client_id)
            .ok_or(RelayError::BadToken)?;
        let old = self.grants.remove(i);
        self.issue(old.device, client_id, now)
    }

    /// Which device a bearer token may reach (for `POST /mcp`).
    pub fn device_for(&self, access: &str, now: Instant) -> Result<u64, RelayError> {
        let h = hash(access);
        let g = self.grants.iter().find(|g| g.access_hash == h).ok_or(RelayError::BadToken)?;
        if g.access_expires < now {
            return Err(RelayError::BadToken);
        }
        let d = self.devices.get(&g.device).ok_or(RelayError::Revoked)?;
        if !d.online {
            return Err(RelayError::DeviceOffline);
        }
        Ok(g.device)
    }

    /// The app removed the connection: every grant for the device ends now.
    pub fn revoke_device_grants(&mut self, device: u64) -> usize {
        let before = self.grants.len();
        self.grants.retain(|g| g.device != device);
        before - self.grants.len()
    }

    /// Forget the device entirely (unpair in the app).
    pub fn remove_device(&mut self, device: u64) {
        self.revoke_device_grants(device);
        self.devices.remove(&device);
    }
}

/// Matches answers coming back on a device's socket to the calls waiting
/// for them. The relay renumbers calls so two Claude sessions can't collide.
#[derive(Default)]
pub struct Router {
    next: u64,
    waiting: HashMap<u64, (u64, serde_json::Value, Instant)>,
}

impl Router {
    /// Wrap a JSON-RPC request from Claude for `device`; returns the frame to
    /// send down the socket.
    pub fn forward(&mut self, device: u64, mut request: serde_json::Value, now: Instant) -> serde_json::Value {
        self.next += 1;
        let original = request.get("id").cloned().unwrap_or(serde_json::Value::Null);
        request["id"] = self.next.into();
        self.waiting.insert(self.next, (device, original, now));
        request
    }

    /// An answer from `device`: the response to return to Claude, with its
    /// own id restored. `None` for an unknown id or another device's call.
    pub fn answer(&mut self, device: u64, mut response: serde_json::Value) -> Option<serde_json::Value> {
        let id = response.get("id")?.as_u64()?;
        if self.waiting.get(&id)?.0 != device {
            return None;
        }
        let (_, original, _) = self.waiting.remove(&id)?;
        response["id"] = original;
        Some(response)
    }

    /// Calls older than `limit`: removed and answered with an error.
    pub fn expire(&mut self, now: Instant, limit: Duration) -> Vec<serde_json::Value> {
        let old: Vec<u64> =
            self.waiting.iter().filter(|(_, (_, _, t))| now.duration_since(*t) > limit).map(|(k, _)| *k).collect();
        old.into_iter()
            .filter_map(|k| self.waiting.remove(&k))
            .map(|(_, id, _)| {
                serde_json::json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "Meadow Sculpt didn't answer in time"}})
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REDIRECT: &str = "https://claude.ai/api/mcp/auth_callback";

    fn pair(relay: &mut Relay, now: Instant) -> (u64, String, Tokens) {
        let (device, token) = relay.register_device().unwrap();
        relay.device_connect(device, &token).unwrap();
        let shown = relay.start_pairing(device, now).unwrap();
        assert_eq!(shown.len(), 8);
        let client = relay.register_client(vec![REDIRECT.into()]).unwrap();
        let verifier = "a".repeat(64);
        let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
        let code = relay.authorize(&client, REDIRECT, &challenge, &shown.to_lowercase(), now).unwrap();
        let tokens = relay.exchange_code(&client, REDIRECT, &code, &verifier, now).unwrap();
        (device, client, tokens)
    }

    #[test]
    fn pkce_follows_rfc_7636() {
        // Appendix B of RFC 7636.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert!(pkce_matches(verifier, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert!(!pkce_matches(verifier, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cX"));
        assert!(!pkce_matches("short", "x"));
    }

    #[test]
    fn pairing_binds_a_grant_to_one_device_and_revoking_ends_it() {
        let mut relay = Relay::default();
        let now = Instant::now();
        let (device, client, tokens) = pair(&mut relay, now);
        assert_eq!(relay.device_for(&tokens.access_token, now), Ok(device));
        let renewed = relay.refresh(&client, &tokens.refresh_token, now).unwrap();
        assert_eq!(
            relay.refresh(&client, &tokens.refresh_token, now),
            Err(RelayError::BadToken),
            "refresh tokens are single use"
        );
        assert_eq!(relay.device_for(&renewed.access_token, now), Ok(device));
        relay.device_disconnect(device);
        assert_eq!(relay.device_for(&renewed.access_token, now), Err(RelayError::DeviceOffline));
        assert_eq!(relay.revoke_device_grants(device), 1);
        assert_eq!(relay.device_for(&renewed.access_token, now), Err(RelayError::BadToken));
        assert_eq!(relay.device_for(&renewed.access_token, now + ACCESS_TTL * 2), Err(RelayError::BadToken));
    }

    #[test]
    fn codes_are_single_use_expire_and_resist_guessing() {
        let mut relay = Relay::default();
        let now = Instant::now();
        let (device, _) = relay.register_device().unwrap();
        let client = relay.register_client(vec![REDIRECT.into()]).unwrap();
        assert_eq!(relay.register_client(vec!["http://evil".into()]), Err(RelayError::BadClient));
        let shown = relay.start_pairing(device, now).unwrap();
        assert_eq!(relay.authorize(&client, "https://other", "c", &shown, now), Err(RelayError::BadClient));
        for _ in 0..PAIRING_ATTEMPTS {
            assert_eq!(relay.authorize(&client, REDIRECT, "c", "WRONGXXX", now), Err(RelayError::BadPairingCode));
        }
        assert_eq!(relay.authorize(&client, REDIRECT, "c", &shown, now), Err(RelayError::PairingExpired));
        let shown = relay.start_pairing(device, now).unwrap();
        assert_eq!(
            relay.authorize(&client, REDIRECT, "c", &shown, now + PAIRING_TTL * 2),
            Err(RelayError::PairingExpired)
        );
        let shown = relay.start_pairing(device, now).unwrap();
        let code = relay.authorize(&client, REDIRECT, "challenge", &shown, now).unwrap();
        assert_eq!(relay.authorize(&client, REDIRECT, "c", &shown, now), Err(RelayError::BadPairingCode), "one use");
        assert_eq!(relay.exchange_code(&client, REDIRECT, &code, &"b".repeat(50), now), Err(RelayError::BadVerifier));
        assert_eq!(
            relay.exchange_code(&client, REDIRECT, &code, &"b".repeat(50), now),
            Err(RelayError::BadCode),
            "consumed"
        );
    }

    #[test]
    fn the_router_restores_ids_and_keeps_devices_apart() {
        let mut router = Router::default();
        let now = Instant::now();
        let frame = router.forward(7, json!({"jsonrpc": "2.0", "id": "abc", "method": "tools/list"}), now);
        let wire = frame["id"].clone();
        assert_ne!(wire, json!("abc"));
        assert_eq!(router.answer(8, json!({"id": wire, "result": {}})), None, "another device can't answer");
        let back = router.answer(7, json!({"jsonrpc": "2.0", "id": wire, "result": {"tools": []}})).unwrap();
        assert_eq!(back["id"], "abc");
        router.forward(7, json!({"id": 1, "method": "tools/call"}), now);
        let expired = router.expire(now + Duration::from_secs(200), Duration::from_secs(120));
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0]["id"], 1);
    }
}
