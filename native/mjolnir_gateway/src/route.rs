//! Host-to-(apex, subdomain, backend) routing table.
//!
//! The table is built from a `LoadedConfig` and consumed by `main.rs`. It is
//! cheap to clone (backing data is an `Arc`) but the **live** table is stored
//! behind an [`arc_swap::ArcSwap`] so SIGHUP can atomically swap it in.

use std::collections::HashMap;
use std::sync::Arc;

use crate::config::{declared_fqdn, Alias, Apex, Fallthrough, LoadedConfig, LocalBackend, Route};

/// Immutable snapshot of the routing state: apex list (sorted for longest-suffix
/// match) + `(apex, subdomain) → backend` map + vanity `(apex, subdomain) → Iroh
/// node` alias map.
#[derive(Debug, Clone)]
pub struct RouteTable {
    /// Apex list, sorted by `suffix.len()` descending so the longest match wins.
    apexes: Arc<Vec<Apex>>,
    /// Flat route list — small N, linear scan is fine.
    routes: Arc<Vec<Route>>,
    /// Flat alias list — vanity subdomains pinned to Iroh node IDs.
    aliases: Arc<Vec<Alias>>,
    /// Explicit routes by full hostname. Wins over a longer apex.
    route_by_fqdn: Arc<HashMap<String, usize>>,
    alias_by_fqdn: Arc<HashMap<String, usize>>,
}

/// How a hostname is classified, before any dial.
#[derive(Debug)]
pub enum HostClass<'a> {
    Local(&'a Route),
    Alias(&'a Alias),
    Iroh { apex: &'a Apex, subdomain: String },
    Parked { apex: &'a Apex, subdomain: String },
    Reject,
}

impl RouteTable {
    /// Build a table from the normalized config. Apexes and route subdomains
    /// must already be lowercased (the config loader enforces this).
    pub fn from_config(cfg: &LoadedConfig) -> Self {
        let mut apexes = cfg.apexes.clone();
        // Longest first — critical for the overlapping-apex test case.
        apexes.sort_by_key(|apex| std::cmp::Reverse(apex.suffix.len()));
        let routes = cfg.routes.clone();
        let aliases = cfg.aliases.clone();
        let (route_by_fqdn, alias_by_fqdn) = index_hosts(&routes, &aliases);
        Self {
            apexes: Arc::new(apexes),
            routes: Arc::new(routes),
            aliases: Arc::new(aliases),
            route_by_fqdn: Arc::new(route_by_fqdn),
            alias_by_fqdn: Arc::new(alias_by_fqdn),
        }
    }

    pub fn apex_by_suffix(&self, suffix: &str) -> Option<&Apex> {
        self.apexes.iter().find(|apex| apex.suffix == suffix)
    }

    pub fn apex_count(&self) -> usize {
        self.apexes.len()
    }

    pub fn route_count(&self) -> usize {
        self.routes.len()
    }

    pub fn apexes(&self) -> &[Apex] {
        &self.apexes
    }

    pub fn routes(&self) -> &[Route] {
        &self.routes
    }

    /// Match a Host header's bare hostname (already stripped of any `:port`
    /// suffix) against the apex list. Returns `(apex_ref, subdomain_lower)` on
    /// success.
    ///
    /// Longest-suffix wins: `git.vm.worldtree.network` with apexes
    /// `{vm.worldtree.network, worldtree.network}` resolves to the former.
    ///
    /// The subdomain is the raw substring before `.<apex>` — **not** split on
    /// `-<port>` (that's an Iroh-path concern).
    pub fn match_host<'a>(&'a self, host: &str) -> Option<(&'a Apex, String)> {
        let host_lower = host.to_ascii_lowercase();
        for apex in self.apexes.iter() {
            // Require a literal `.<apex>` boundary OR exact equality.
            if host_lower == apex.suffix {
                return Some((apex, String::new()));
            }
            let boundary = format!(".{}", apex.suffix);
            if let Some(prefix) = host_lower.strip_suffix(&boundary) {
                return Some((apex, prefix.to_owned()));
            }
        }
        None
    }

    /// Look up a local backend for `(apex, subdomain)`.
    pub fn lookup_local(&self, apex: &Apex, subdomain: &str) -> Option<LocalBackend> {
        let sub_lower = subdomain.to_ascii_lowercase();
        self.routes
            .iter()
            .find(|r| r.apex == apex.suffix && r.subdomain == sub_lower)
            .map(|r| r.backend.clone())
    }

    /// Look up the retained Iroh fallback for `(apex, subdomain)`. On hit (the
    /// route shadowed an alias), returns the synthetic `<node>[-<port>]`
    /// subdomain to feed into the Iroh proxy path — used for self-healing
    /// failover when the local backend is unreachable (Phase 3).
    pub fn lookup_local_fallback(&self, apex: &Apex, subdomain: &str) -> Option<String> {
        let sub_lower = subdomain.to_ascii_lowercase();
        self.routes
            .iter()
            .find(|r| r.apex == apex.suffix && r.subdomain == sub_lower)
            .and_then(|r| r.fallback_target_subdomain())
    }

    /// Look up a vanity alias for `(apex, subdomain)`. On hit, returns the
    /// synthetic `<node>[-<port>]` subdomain string to feed into the Iroh proxy
    /// path — letting a friendly name like `zine` resolve to a pinned node ID.
    pub fn lookup_alias(&self, apex: &Apex, subdomain: &str) -> Option<String> {
        let sub_lower = subdomain.to_ascii_lowercase();
        self.aliases
            .iter()
            .find(|a| a.apex == apex.suffix && a.subdomain == sub_lower)
            .map(|a| a.target_subdomain())
    }

    pub fn alias_count(&self) -> usize {
        self.aliases.len()
    }

    /// Strip a `:port` suffix, then match a full hostname route, then an alias,
    /// and only then the longest apex. A literal `-3000` label is preserved.
    pub fn classify_host<'a>(&'a self, host: &str) -> HostClass<'a> {
        let host_lower = normalize_host(host);
        if let Some(index) = self.route_by_fqdn.get(&host_lower) {
            return HostClass::Local(&self.routes[*index]);
        }
        if let Some(index) = self.alias_by_fqdn.get(&host_lower) {
            return HostClass::Alias(&self.aliases[*index]);
        }
        let Some((apex, subdomain)) = self.match_host(&host_lower) else {
            return HostClass::Reject;
        };
        if subdomain.is_empty() {
            if apex.fallthrough == Fallthrough::Parked {
                return HostClass::Parked { apex, subdomain };
            }
            return HostClass::Reject;
        }
        match apex.fallthrough {
            Fallthrough::Iroh => HostClass::Iroh { apex, subdomain },
            Fallthrough::Parked => HostClass::Parked { apex, subdomain },
            Fallthrough::None | Fallthrough::Sites => HostClass::Reject,
        }
    }

    /// The longest apex over a hostname, normalized as [`Self::classify_host`]
    /// normalizes it. A rejected name can still be under one.
    pub fn host_apex(&self, host: &str) -> Option<&Apex> {
        self.match_host(&normalize_host(host)).map(|(apex, _)| apex)
    }

    pub fn class_word(&self, host: &str) -> &'static str {
        match self.classify_host(host) {
            HostClass::Local(_) => "local",
            HostClass::Alias(_) | HostClass::Iroh { .. } => "iroh",
            HostClass::Parked { .. } => "parked",
            HostClass::Reject => "reject",
        }
    }
}

/// Without a `:port`, surrounding space and trailing dots, in lower case.
pub fn normalize_host(host: &str) -> String {
    let bare = host.split(':').next().unwrap_or(host);
    bare.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn index_hosts(
    routes: &[Route],
    aliases: &[Alias],
) -> (HashMap<String, usize>, HashMap<String, usize>) {
    let mut route_by_fqdn = HashMap::new();
    for (index, route) in routes.iter().enumerate() {
        route_by_fqdn
            .entry(declared_fqdn(&route.apex, &route.subdomain))
            .or_insert(index);
    }
    let mut alias_by_fqdn = HashMap::new();
    for (index, alias) in aliases.iter().enumerate() {
        alias_by_fqdn
            .entry(declared_fqdn(&alias.apex, &alias.subdomain))
            .or_insert(index);
    }
    (route_by_fqdn, alias_by_fqdn)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Alias, Apex, Fallthrough, Route};

    fn apex(suffix: &str, ft: Fallthrough) -> Apex {
        Apex {
            suffix: suffix.to_owned(),
            fallthrough: ft,
            wildcard: ft.default_wildcard(),
        }
    }

    fn table(apexes: Vec<Apex>, routes: Vec<Route>) -> RouteTable {
        // Cannot call from_config without a LoadedConfig — build directly and
        // manually sort.
        let mut apexes = apexes;
        apexes.sort_by_key(|apex| std::cmp::Reverse(apex.suffix.len()));
        let (route_by_fqdn, alias_by_fqdn) = index_hosts(&routes, &[]);
        RouteTable {
            apexes: Arc::new(apexes),
            routes: Arc::new(routes),
            aliases: Arc::new(Vec::new()),
            route_by_fqdn: Arc::new(route_by_fqdn),
            alias_by_fqdn: Arc::new(alias_by_fqdn),
        }
    }

    /// Like `table` but also seeds the alias list.
    fn table_with_aliases(
        apexes: Vec<Apex>,
        routes: Vec<Route>,
        aliases: Vec<Alias>,
    ) -> RouteTable {
        let mut apexes = apexes;
        apexes.sort_by_key(|apex| std::cmp::Reverse(apex.suffix.len()));
        let (route_by_fqdn, alias_by_fqdn) = index_hosts(&routes, &aliases);
        RouteTable {
            apexes: Arc::new(apexes),
            routes: Arc::new(routes),
            aliases: Arc::new(aliases),
            route_by_fqdn: Arc::new(route_by_fqdn),
            alias_by_fqdn: Arc::new(alias_by_fqdn),
        }
    }

    #[test]
    fn apex_match_longest_suffix_overlapping() {
        // `vm.worldtree.network` and `worldtree.network` both match
        // `git.vm.worldtree.network`; the longer one must win.
        let t = table(
            vec![
                apex("worldtree.network", Fallthrough::None),
                apex("vm.worldtree.network", Fallthrough::Iroh),
            ],
            vec![],
        );
        let (a, sub) = t.match_host("git.vm.worldtree.network").expect("match");
        assert_eq!(a.suffix, "vm.worldtree.network");
        assert_eq!(sub, "git");

        // And the short-apex request correctly resolves to the short apex.
        let (a2, sub2) = t.match_host("git.worldtree.network").expect("match");
        assert_eq!(a2.suffix, "worldtree.network");
        assert_eq!(sub2, "git");
    }

    #[test]
    fn apex_match_longest_suffix_disjoint() {
        let t = table(
            vec![
                apex("alice.dev", Fallthrough::Iroh),
                apex("bob.net", Fallthrough::None),
            ],
            vec![],
        );
        let (a, sub) = t.match_host("foo.alice.dev").expect("match");
        assert_eq!(a.suffix, "alice.dev");
        assert_eq!(sub, "foo");

        let (a, sub) = t.match_host("bar.bob.net").expect("match");
        assert_eq!(a.suffix, "bob.net");
        assert_eq!(sub, "bar");

        // Host not under any apex → None.
        assert!(t.match_host("foo.carol.io").is_none());
    }

    #[test]
    fn apex_match_requires_dot_boundary() {
        // `evm.worldtree.network` must not match apex `vm.worldtree.network`.
        let t = table(
            vec![apex("vm.worldtree.network", Fallthrough::Iroh)],
            vec![],
        );
        assert!(t.match_host("evm.worldtree.network").is_none());
    }

    #[test]
    fn apex_match_exact_equals_empty_subdomain() {
        // Host == apex → match with empty subdomain (caller decides to 400).
        let t = table(vec![apex("worldtree.network", Fallthrough::None)], vec![]);
        let (a, sub) = t.match_host("worldtree.network").expect("match");
        assert_eq!(a.suffix, "worldtree.network");
        assert_eq!(sub, "");
    }

    #[test]
    fn route_lookup_uses_raw_subdomain_not_port_split() {
        // A route declared as `git-3001` under apex `worldtree.network` must
        // match a request for `git-3001.worldtree.network` and NOT be
        // interpreted as `git` + port 3001.
        let t = table(
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![Route {
                apex: "worldtree.network".into(),
                subdomain: "git-3001".into(),
                backend: LocalBackend::Tcp("127.0.0.1:3000".parse().unwrap()),
                fallback_node: None,
                fallback_port: None,
            }],
        );
        let (a, sub) = t.match_host("git-3001.worldtree.network").expect("match");
        assert_eq!(sub, "git-3001");
        let backend = t.lookup_local(a, &sub).expect("route hit");
        assert_eq!(
            backend,
            LocalBackend::Tcp("127.0.0.1:3000".parse().unwrap())
        );
    }

    #[test]
    fn lookup_local_matches_empty_apex_route() {
        // An apex-level route (subdomain="") is looked up with the empty
        // subdomain that match_host yields for a bare apex host.
        let t = table(
            vec![apex("startupcentral.build", Fallthrough::None)],
            vec![Route {
                apex: "startupcentral.build".into(),
                subdomain: String::new(),
                backend: LocalBackend::Tcp("127.0.0.1:3000".parse().unwrap()),
                fallback_node: None,
                fallback_port: None,
            }],
        );
        let (a, sub) = t.match_host("startupcentral.build").expect("match");
        assert_eq!(sub, "", "bare apex yields empty subdomain");
        let backend = t.lookup_local(a, &sub).expect("apex route hit");
        assert_eq!(
            backend,
            LocalBackend::Tcp("127.0.0.1:3000".parse().unwrap())
        );
    }

    #[test]
    fn nested_subdomain_preserves_dots() {
        // `git.internal.worldtree.network` under apex `worldtree.network` must
        // yield subdomain `git.internal` — the internal dot is preserved verbatim.
        let t = table(vec![apex("worldtree.network", Fallthrough::None)], vec![]);
        let (a, sub) = t
            .match_host("git.internal.worldtree.network")
            .expect("match");
        assert_eq!(a.suffix, "worldtree.network");
        assert_eq!(
            sub, "git.internal",
            "dots inside subdomain must be preserved"
        );
    }

    #[test]
    fn case_insensitive_tom_matches_git() {
        // Host sent as `Git.Worldtree.NETWORK`, route declared as `git`.
        let t = table(
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![Route {
                apex: "worldtree.network".into(),
                subdomain: "git".into(),
                backend: LocalBackend::Tcp("127.0.0.1:3000".parse().unwrap()),
                fallback_node: None,
                fallback_port: None,
            }],
        );
        let (a, sub) = t.match_host("Git.Worldtree.NETWORK").expect("match");
        assert_eq!(sub, "git");
        assert!(t.lookup_local(a, &sub).is_some());
    }

    // A valid 52-char z32 string that decodes to 32 bytes.
    const NODE_Z32: &str = "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u";

    fn alias(apex: &str, sub: &str, port: Option<u16>) -> Alias {
        Alias {
            apex: apex.into(),
            subdomain: sub.into(),
            node_z32: NODE_Z32.into(),
            port,
        }
    }

    #[test]
    fn alias_lookup_hit_renders_synthetic_subdomain() {
        // `zine.identikey.io` under a `none` apex still resolves via the alias,
        // yielding the synthetic `<node>` subdomain (no port → bare node).
        let t = table_with_aliases(
            vec![apex("identikey.io", Fallthrough::None)],
            vec![],
            vec![alias("identikey.io", "zine", None)],
        );
        let (a, sub) = t.match_host("zine.identikey.io").expect("match");
        assert!(t.lookup_local(a, &sub).is_none(), "no local route");
        assert_eq!(t.lookup_alias(a, &sub).as_deref(), Some(NODE_Z32));
    }

    #[test]
    fn alias_lookup_appends_port() {
        let t = table_with_aliases(
            vec![apex("identikey.io", Fallthrough::None)],
            vec![],
            vec![alias("identikey.io", "zine", Some(3000))],
        );
        let (a, sub) = t.match_host("zine.identikey.io").expect("match");
        assert_eq!(
            t.lookup_alias(a, &sub).as_deref(),
            Some(format!("{NODE_Z32}-3000").as_str())
        );
    }

    #[test]
    fn alias_lookup_is_case_insensitive_and_apex_scoped() {
        let t = table_with_aliases(
            vec![apex("identikey.io", Fallthrough::None)],
            vec![],
            vec![alias("identikey.io", "zine", None)],
        );
        let (a, sub) = t.match_host("ZINE.identikey.io").expect("match");
        assert!(
            t.lookup_alias(a, &sub).is_some(),
            "matching is case-insensitive"
        );
        // A different subdomain under the same apex misses.
        let (a2, sub2) = t.match_host("other.identikey.io").expect("match");
        assert!(t.lookup_alias(a2, &sub2).is_none());
    }

    #[test]
    fn lookup_local_fallback_returns_retained_iroh_target() {
        // A route that shadowed an alias carries the alias's node as a fallback;
        // lookup_local_fallback renders the synthetic `<node>-<port>` subdomain.
        let t = table_with_aliases(
            vec![apex("identikey.io", Fallthrough::None)],
            vec![Route {
                apex: "identikey.io".into(),
                subdomain: "zine".into(),
                backend: LocalBackend::Tcp("10.0.0.5:3000".parse().unwrap()),
                fallback_node: Some(NODE_Z32.into()),
                fallback_port: Some(3000),
            }],
            vec![],
        );
        let (a, sub) = t.match_host("zine.identikey.io").expect("match");
        assert!(t.lookup_local(a, &sub).is_some(), "local route present");
        assert_eq!(
            t.lookup_local_fallback(a, &sub).as_deref(),
            Some(format!("{NODE_Z32}-3000").as_str())
        );
    }

    #[test]
    fn lookup_local_fallback_none_when_no_fallback() {
        let t = table(
            vec![apex("identikey.io", Fallthrough::None)],
            vec![Route {
                apex: "identikey.io".into(),
                subdomain: "git".into(),
                backend: LocalBackend::Tcp("10.0.0.5:3000".parse().unwrap()),
                fallback_node: None,
                fallback_port: None,
            }],
        );
        let (a, sub) = t.match_host("git.identikey.io").expect("match");
        assert!(t.lookup_local_fallback(a, &sub).is_none());
    }

    #[test]
    fn nested_apex_does_not_steal_a_full_hostname_route_or_alias() {
        let t = table_with_aliases(
            vec![
                apex("example.com", Fallthrough::None),
                apex("team.example.com", Fallthrough::Iroh),
            ],
            vec![Route {
                apex: "example.com".into(),
                subdomain: "shop.team".into(),
                backend: LocalBackend::Tcp("127.0.0.1:9".parse().unwrap()),
                fallback_node: None,
                fallback_port: None,
            }],
            vec![alias("example.com", "team", None)],
        );
        assert!(matches!(
            t.classify_host("shop.team.example.com"),
            HostClass::Local(route) if route.subdomain == "shop.team"
        ));
        assert!(matches!(
            t.classify_host("team.example.com"),
            HostClass::Alias(_)
        ));
        assert_eq!(t.class_word("node-3000.team.example.com"), "iroh");
        assert_eq!(t.class_word("shop.team.example.com:443"), "local");
    }

    #[test]
    fn wildcard_flag_does_not_change_none_routing() {
        let t = table(
            vec![Apex {
                suffix: "example.com".into(),
                fallthrough: Fallthrough::None,
                wildcard: true,
            }],
            vec![],
        );
        assert_eq!(t.class_word("nope.example.com"), "reject");
    }
}
