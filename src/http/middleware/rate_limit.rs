//! Per-client rate limiting for the dashboard API.
//!
//! The S3 surface is deliberately excluded: a Docker registry push issues hundreds of
//! part uploads, and a per-IP counter would throttle a legitimate client into a failure
//! the protocol has no way to report. The TypeScript service made the same split.
//!
//! The store is bounded. An unbounded `HashMap` keyed by client IP is a memory leak an
//! attacker controls, so expired entries are swept on insert and, once the map is at
//! capacity, the entry closest to expiry is dropped to make room.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use laravel::http::{Json, Next, Request, Response, StatusCode, middleware};
use laravel::prelude::*;
use serde_json::json;

use crate::config::TeleUploaderConfig;

/// The most clients the store will track at once.
const MAX_STORE_ENTRIES: usize = 50_000;

#[derive(Clone, Copy)]
struct Entry {
    count: u64,
    reset_at: Instant,
}

static STORE: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The client network to key on.
///
/// Behind the proxy the forwarded header carries the real client, and it is only trusted
/// when `TRUST_PROXY` is set — otherwise any client could mint a fresh identity per
/// request by inventing the header.
///
/// IPv6 is truncated to a `/64` network, matching the framework's guest and login
/// throttling: otherwise an attacker with one prefix can rotate addresses to get a fresh
/// budget on every request. IPv4 stays per-address.
fn client_ip(request: &Request, trust_proxy: bool) -> String {
    if !trust_proxy {
        return ip_network(request.ip());
    }

    if let Some(forwarded) = request.header("x-forwarded-for")
        && let Some(first) = forwarded.split(',').next().map(str::trim).filter(|v| !v.is_empty())
    {
        return normalize_ip(first);
    }

    if let Some(real) = request.header("x-real-ip").map(str::trim).filter(|v| !v.is_empty()) {
        return normalize_ip(real);
    }

    ip_network(request.ip())
}

/// Groups IPv6 addresses by their `/64` prefix and leaves IPv4 untouched.
fn ip_network(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => {
            // IPv4-mapped addresses are IPv4 clients carried over an IPv6 socket;
            // truncating them to /64 would collapse every such client into one bucket.
            if let Some(v4) = ip.to_ipv4_mapped() {
                return v4.to_string();
            }
            let mut octets = ip.octets();
            octets[8..].fill(0);
            std::net::Ipv6Addr::from(octets).to_string()
        }
    }
}

/// Normalizes an address from a forwarded header, keeping unparseable values as-is.
fn normalize_ip(value: &str) -> String {
    match value.parse::<IpAddr>() {
        Ok(ip) => ip_network(ip),
        Err(_) => value.to_owned(),
    }
}

/// Counts one request for `key`, returning whether it is within the limit.
fn check(key: &str, window: Duration, max_requests: u64) -> bool {
    let now = Instant::now();
    let Ok(mut store) = STORE.lock() else {
        // A poisoned lock means a previous holder panicked mid-update. Refusing the
        // request would take the whole API down for a fault that has already happened;
        // allowing it keeps the service answering.
        return true;
    };

    if let Some(entry) = store.get_mut(key) {
        if now >= entry.reset_at {
            *entry = Entry {
                count: 1,
                reset_at: now + window,
            };
            return true;
        }
        if entry.count >= max_requests {
            return false;
        }
        entry.count += 1;
        return true;
    }

    // Only pay for the sweep on insert, and only once the map is large enough for it to
    // matter.
    if store.len() >= MAX_STORE_ENTRIES {
        store.retain(|_, entry| now < entry.reset_at);
        while store.len() >= MAX_STORE_ENTRIES {
            let Some(victim) = eviction_victim(&store) else {
                break;
            };
            store.remove(&victim);
        }
    }

    store.insert(
        key.to_owned(),
        Entry {
            count: 1,
            reset_at: now + window,
        },
    );
    true
}

/// Picks the entry to drop when the store is full.
///
/// The victim is the entry closest to expiry: its window is nearly over, so forgetting it
/// costs the least protection. `HashMap` iteration order is arbitrary, which is why the
/// victim is chosen by `reset_at` rather than by position.
fn eviction_victim(store: &HashMap<String, Entry>) -> Option<String> {
    store
        .iter()
        .min_by_key(|(_, entry)| entry.reset_at)
        .map(|(key, _)| key.clone())
}

/// Drops every expired entry. Called from the housekeeping tick.
pub fn sweep() -> usize {
    let now = Instant::now();
    let Ok(mut store) = STORE.lock() else {
        return 0;
    };
    let before = store.len();
    store.retain(|_, entry| now < entry.reset_at);
    before - store.len()
}

/// How many clients are currently tracked, and the configured limits.
pub fn stats(window_ms: u64, max_requests: u64) -> serde_json::Value {
    let tracked = STORE.lock().map(|store| store.len()).unwrap_or(0);
    json!({
        "trackedIps": tracked,
        "windowSize": window_ms,
        "maxRequests": max_requests,
        "maxTrackedIps": MAX_STORE_ENTRIES,
    })
}

/// Rejects a client that has spent its window.
#[middleware]
pub async fn rate_limit(config: Inject<TeleUploaderConfig>, request: Request, next: Next) -> Response {
    let ip = client_ip(&request, config.trust_proxy);
    let window = Duration::from_millis(config.rate_limit_window_ms);

    if !check(&ip, window, config.rate_limit_max_requests) {
        return Response::new((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "Rate limit exceeded" })),
        ));
    }

    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv6_addresses_share_a_64_budget() {
        let a = normalize_ip("2001:db8:85a3:1234:1:2:3:4");
        let b = normalize_ip("2001:db8:85a3:1234:ffff::1");
        let c = normalize_ip("2001:db8:85a3:1235::1");

        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(normalize_ip("203.0.113.1"), "203.0.113.1");
        assert_eq!(normalize_ip("203.0.113.2"), "203.0.113.2");
        assert_eq!(normalize_ip("::ffff:203.0.113.1"), normalize_ip("203.0.113.1"));
        assert_eq!(normalize_ip("unknown"), "unknown");
    }

    #[test]
    fn counts_up_to_the_limit_then_refuses() {
        let window = Duration::from_secs(60);
        assert!(check("test-a", window, 2));
        assert!(check("test-a", window, 2));
        assert!(!check("test-a", window, 2));
    }

    #[test]
    fn separate_keys_do_not_share_a_budget() {
        let window = Duration::from_secs(60);
        assert!(check("test-b", window, 1));
        assert!(check("test-c", window, 1));
    }

    #[test]
    fn a_zero_window_resets_every_request() {
        let window = Duration::ZERO;
        assert!(check("test-d", window, 1));
        assert!(check("test-d", window, 1));
    }

    /// The store is bounded by dropping the entry closest to expiry, not an arbitrary one.
    ///
    /// `store.keys().next()` on a `HashMap` returns whatever the hash order happens to put
    /// first, so the eviction this replaced could drop the counter of the client currently
    /// being throttled and hand it a fresh budget.
    #[test]
    fn the_entry_closest_to_expiry_is_dropped_first() {
        let now = Instant::now();
        let mut store = HashMap::new();
        for (key, millis) in [("long", 5_000u64), ("short", 1_000), ("middle", 3_000)] {
            store.insert(
                key.to_owned(),
                Entry {
                    count: 1,
                    reset_at: now + Duration::from_millis(millis),
                },
            );
        }

        assert_eq!(eviction_victim(&store).as_deref(), Some("short"));

        store.remove("short");
        assert_eq!(eviction_victim(&store).as_deref(), Some("middle"));

        assert_eq!(eviction_victim(&HashMap::new()), None);
    }
}
