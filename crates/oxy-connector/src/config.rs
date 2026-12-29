//! The relay address the user typed, and the device token kept on disk.

use std::path::{Path, PathBuf};

/// Where the app connects: the relay's WebSocket for devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayUrl {
    /// TLS (`wss://`). Plain `ws://` is allowed only to this machine, for
    /// testing a relay run locally with `wrangler dev`.
    pub tls: bool,
    pub host: String,
    pub port: u16,
    /// Path of the device socket, e.g. `/device`.
    pub path: String,
    /// What to show and what to add in Claude: `https://host/mcp`.
    pub mcp_url: String,
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

impl RelayUrl {
    /// Accepts the relay's base address in any of the forms a person might
    /// paste: `https://relay.example.workers.dev`, with `/mcp` on the end,
    /// or `wss://…`. Anything else than TLS is refused unless it is local.
    pub fn parse(input: &str) -> Result<RelayUrl, String> {
        let text = input.trim();
        if text.is_empty() {
            return Err("Enter the relay address first.".into());
        }
        let (tls, rest) = if let Some(r) = text.strip_prefix("https://").or_else(|| text.strip_prefix("wss://")) {
            (true, r)
        } else if let Some(r) = text.strip_prefix("http://").or_else(|| text.strip_prefix("ws://")) {
            (false, r)
        } else {
            return Err("The relay address starts with https://".into());
        };
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        if authority.is_empty() || authority.contains('@') || authority.contains(char::is_whitespace) {
            return Err("That relay address has no valid host.".into());
        }
        let default_port = if tls { 443 } else { 80 };
        let split = if authority.starts_with('[') {
            authority.find("]:").map(|i| (&authority[..=i], &authority[i + 2..]))
        } else {
            authority.rsplit_once(':')
        };
        let (host, port) = match split {
            Some((h, p)) => {
                let port = p.parse::<u16>().map_err(|_| "That relay address has a bad port.".to_owned())?;
                (h.to_owned(), port)
            }
            None => (authority.to_owned(), default_port),
        };
        if !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':')) {
            return Err("That relay address has no valid host.".into());
        }
        if !tls && !is_loopback(&host) {
            return Err("Use https:// for the relay (plain http only works for a relay on this computer).".into());
        }
        let mut base = path.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').to_owned();
        for suffix in ["/mcp", "/device"] {
            if let Some(b) = base.strip_suffix(suffix) {
                base = b.to_owned();
            }
        }
        let scheme = if tls { "https" } else { "http" };
        let shown = if port == default_port { host.clone() } else { format!("{host}:{port}") };
        Ok(RelayUrl {
            tls,
            host,
            port,
            path: format!("{base}/device"),
            mcp_url: format!("{scheme}://{shown}{base}/mcp"),
        })
    }

    /// The `Host` header value.
    pub fn host_header(&self) -> String {
        let default_port = if self.tls { 443 } else { 80 };
        if self.port == default_port { self.host.clone() } else { format!("{}:{}", self.host, self.port) }
    }
}

/// The device token the relay issued on first connection, kept in its own
/// file beside the settings (private permissions on Unix; the app's own
/// storage on Android), never in settings.txt and never logged.
#[derive(Debug, Clone)]
pub struct DeviceStore {
    path: PathBuf,
}

pub const FILE_NAME: &str = "claude_connector_device";

/// The relay's device token shape: `msd_<32 hex>_<64 hex>`.
pub fn valid_device_token(token: &str) -> bool {
    let Some(rest) = token.strip_prefix("msd_") else { return false };
    let Some((id, secret)) = rest.split_once('_') else { return false };
    id.len() == 32 && secret.len() == 64 && (id.bytes().chain(secret.bytes())).all(|b| b.is_ascii_hexdigit())
}

impl DeviceStore {
    pub fn in_dir(dir: &Path) -> DeviceStore {
        DeviceStore { path: dir.join(FILE_NAME) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The saved token for `relay` (a token is only good at the relay that issued it).
    pub fn load(&self, relay: &RelayUrl) -> Option<String> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        let mut lines = text.lines();
        let saved_for = lines.next()?.trim();
        let token = lines.next()?.trim();
        (saved_for == relay.mcp_url && valid_device_token(token)).then(|| token.to_owned())
    }

    pub fn save(&self, relay: &RelayUrl, token: &str) -> std::io::Result<()> {
        if !valid_device_token(token) {
            return Err(std::io::Error::other("not a device token"));
        }
        let dir = self.path.parent().ok_or_else(|| std::io::Error::other("no folder"))?;
        std::fs::create_dir_all(dir)?;
        let tmp = self.path.with_extension("tmp");
        {
            use std::io::Write;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&tmp)?;
            file.write_all(format!("{}\n{token}\n", relay.mcp_url).as_bytes())?;
            file.sync_all()?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, &self.path)
    }

    pub fn clear(&self) -> std::io::Result<()> {
        if let Ok(meta) = std::fs::metadata(&self.path) {
            let _ = std::fs::write(&self.path, vec![0u8; meta.len() as usize]);
            std::fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_addresses_in_the_forms_people_paste() {
        let u = RelayUrl::parse(" https://meadow-sculpt-relay.me.workers.dev/mcp ").unwrap();
        assert_eq!(
            u,
            RelayUrl {
                tls: true,
                host: "meadow-sculpt-relay.me.workers.dev".into(),
                port: 443,
                path: "/device".into(),
                mcp_url: "https://meadow-sculpt-relay.me.workers.dev/mcp".into(),
            }
        );
        assert_eq!(RelayUrl::parse("wss://r.example/base/device").unwrap().mcp_url, "https://r.example/base/mcp");
        assert_eq!(RelayUrl::parse("https://r.example:8443/").unwrap().host_header(), "r.example:8443");
        let local = RelayUrl::parse("http://127.0.0.1:8787").unwrap();
        assert!(!local.tls);
        assert_eq!(local.port, 8787);
        assert_eq!(local.mcp_url, "http://127.0.0.1:8787/mcp");
        assert!(RelayUrl::parse("http://relay.example").is_err(), "plain http only for this machine");
        assert!(RelayUrl::parse("relay.example").is_err());
        assert!(RelayUrl::parse("https://user@relay.example").is_err());
        assert!(RelayUrl::parse("https://relay.example:99999").is_err());
        assert!(RelayUrl::parse("").is_err());
        assert_eq!(RelayUrl::parse("ws://[::1]:9").unwrap().host, "[::1]");
        assert_eq!(RelayUrl::parse("ws://[::1]").unwrap().port, 80);
    }

    #[test]
    fn the_device_token_is_saved_privately_and_only_for_its_relay() {
        let dir = std::env::temp_dir().join(format!("oxy-connector-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = DeviceStore::in_dir(&dir);
        let relay = RelayUrl::parse("https://a.example").unwrap();
        let other = RelayUrl::parse("https://b.example").unwrap();
        let token = format!("msd_{}_{}", "a".repeat(32), "b".repeat(64));
        assert!(store.load(&relay).is_none());
        assert!(store.save(&relay, "msd_bad").is_err());
        store.save(&relay, &token).unwrap();
        assert_eq!(store.load(&relay), Some(token));
        assert_eq!(store.load(&other), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(store.path()).unwrap().permissions().mode() & 0o777, 0o600);
        }
        store.clear().unwrap();
        assert!(store.load(&relay).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
