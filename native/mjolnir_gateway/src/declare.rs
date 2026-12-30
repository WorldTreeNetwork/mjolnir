//! Which issuer each name has. The base configuration decides first and the
//! requests file last, so a request can never take a name the operator
//! declared or reserved.
//!
//! For a name, the first rule that applies wins: the pin (`dns-01`), a base
//! `[[cert]]` (`manual`), the `certificates` value of the apex the base
//! configuration yields the name for, and the requests file (`http-01`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::Serialize;

use crate::store::Authority;

/// How a name's certificate comes to exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Issuer {
    #[serde(rename = "dns-01")]
    Dns01,
    #[serde(rename = "http-01")]
    Http01,
    #[serde(rename = "manual")]
    Manual,
}

/// The rule that decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredBy {
    Pin,
    Cert,
    Domain,
    Request,
}

/// Why a name the base configuration yields has no issuer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    NotInPin,
    CertificatesNone,
    WildcardNeedsDns01,
}

/// The `certificates` key of a `[[domain]]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Certificates {
    #[default]
    Dns01,
    Http01,
    None,
}

impl Certificates {
    pub fn parse(text: Option<&str>) -> Result<Self, String> {
        match text {
            None | Some("dns-01") => Ok(Self::Dns01),
            Some("http-01") => Ok(Self::Http01),
            Some("none") => Ok(Self::None),
            Some(other) => Err(format!(
                "invalid certificates value {other:?}; must be \"dns-01\", \"http-01\" or \"none\""
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dns01 => "dns-01",
            Self::Http01 => "http-01",
            Self::None => "none",
        }
    }
}

/// What the rules say about one name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Declaration {
    /// `None` for a reserved name.
    pub issuer: Option<Issuer>,
    pub declared_by: DeclaredBy,
    /// The `[[domain]]` the name belongs to under the longest-suffix rule.
    pub apex: Option<String>,
    pub reason: Option<Reason>,
}

impl Declaration {
    /// The authority word the gateway's issuer acts under, or `None` when it
    /// may not act for this name.
    pub fn word(&self) -> Option<Authority> {
        match (self.issuer?, self.declared_by) {
            (Issuer::Dns01, _) => Some(Authority::Dns01),
            (Issuer::Http01, DeclaredBy::Request) => Some(Authority::Request),
            (Issuer::Http01, _) => Some(Authority::Http01),
            (Issuer::Manual, _) => None,
        }
    }

    pub fn by_request(&self) -> bool {
        self.declared_by == DeclaredBy::Request
    }

    fn request() -> Self {
        Self {
            issuer: Some(Issuer::Http01),
            declared_by: DeclaredBy::Request,
            apex: None,
            reason: None,
        }
    }
}

/// A name the base configuration yields, and the apex it yields it for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Yielded {
    pub name: String,
    pub apex: String,
}

/// Two apexes yield one name and give it different values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tie {
    pub name: String,
    pub decided_by: String,
    pub outranked: String,
}

/// Every name the base configuration declares or reserves, in a stable order:
/// the pin, then the `[[cert]]` hosts, then what the apexes yield.
#[derive(Debug, Clone, Default)]
pub struct Base {
    rows: Vec<(String, Declaration)>,
    pub ties: Vec<Tie>,
}

impl Base {
    pub fn new(
        pin: Option<&[String]>,
        cert_hosts: &[String],
        yielded: &[Yielded],
        apexes: &[(String, Certificates)],
    ) -> Self {
        let value_of = |apex: &str| {
            apexes
                .iter()
                .find(|(suffix, _)| suffix == apex)
                .map(|(_, value)| *value)
                .unwrap_or_default()
        };
        // The apex with the longest suffix decides, in whichever order the
        // blocks appear. Two apexes that yield one name are both suffixes of
        // it, so their lengths differ.
        let mut order: Vec<&str> = Vec::new();
        let mut deciding: HashMap<&str, &str> = HashMap::new();
        let mut ties = Vec::new();
        for item in yielded {
            match deciding.get(item.name.as_str()).copied() {
                None => {
                    order.push(&item.name);
                    deciding.insert(&item.name, &item.apex);
                }
                Some(current) if current == item.apex => {}
                Some(current) => {
                    let (winner, loser) = if item.apex.len() > current.len() {
                        (item.apex.as_str(), current)
                    } else {
                        (current, item.apex.as_str())
                    };
                    deciding.insert(&item.name, winner);
                    if value_of(winner) != value_of(loser) {
                        ties.push(Tie {
                            name: item.name.clone(),
                            decided_by: winner.to_owned(),
                            outranked: loser.to_owned(),
                        });
                    }
                }
            }
        }
        let apex_of = |name: &str| -> Option<String> {
            if let Some(apex) = deciding.get(name) {
                return Some((*apex).to_owned());
            }
            let bare = name.strip_prefix("*.").unwrap_or(name);
            apexes
                .iter()
                .map(|(suffix, _)| suffix)
                .filter(|suffix| {
                    bare == suffix.as_str()
                        || bare
                            .strip_suffix(suffix.as_str())
                            .is_some_and(|rest| rest.ends_with('.'))
                })
                .max_by_key(|suffix| suffix.len())
                .cloned()
        };

        let mut rows: Vec<(String, Declaration)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut push = |name: &str, declaration: Declaration| {
            if seen.insert(name.to_owned()) {
                rows.push((name.to_owned(), declaration));
            }
        };
        for name in pin.unwrap_or_default() {
            push(
                name,
                Declaration {
                    issuer: Some(Issuer::Dns01),
                    declared_by: DeclaredBy::Pin,
                    apex: apex_of(name),
                    reason: None,
                },
            );
        }
        for host in cert_hosts {
            push(
                host,
                Declaration {
                    issuer: Some(Issuer::Manual),
                    declared_by: DeclaredBy::Cert,
                    apex: apex_of(host),
                    reason: None,
                },
            );
        }
        for name in order {
            let apex = deciding[name];
            let (issuer, reason) = match value_of(apex) {
                Certificates::Dns01 if pin.is_some() => (None, Some(Reason::NotInPin)),
                Certificates::Dns01 => (Some(Issuer::Dns01), None),
                Certificates::Http01 if name.starts_with("*.") => {
                    (None, Some(Reason::WildcardNeedsDns01))
                }
                Certificates::Http01 => (Some(Issuer::Http01), None),
                Certificates::None => (None, Some(Reason::CertificatesNone)),
            };
            push(
                name,
                Declaration {
                    issuer,
                    declared_by: DeclaredBy::Domain,
                    apex: Some(apex.to_owned()),
                    reason,
                },
            );
        }
        Self { rows, ties }
    }

    /// The DNS-01 list: every name whose declared issuer is `dns-01`.
    pub fn dns01_names(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|(_, declaration)| declaration.issuer == Some(Issuer::Dns01))
            .map(|(name, _)| name.clone())
            .collect()
    }
}

/// One name of the combined list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub declaration: Declaration,
    /// The requests file lists the name, whether or not that decides.
    pub requested: bool,
}

/// The base configuration and one requests list together: one row for every
/// name that is declared, reserved or requested. Requested names come last,
/// in the order of the file.
#[derive(Debug, Clone, Default)]
pub struct Declared {
    rows: Vec<Row>,
    index: HashMap<String, usize>,
    /// Position of each requested name in the requests list.
    positions: HashMap<String, usize>,
}

impl Declared {
    pub fn new(base: &Base, requested: &[String]) -> Self {
        let mut positions = HashMap::new();
        for (position, name) in requested.iter().enumerate() {
            positions.entry(name.clone()).or_insert(position);
        }
        let mut rows: Vec<Row> = base
            .rows
            .iter()
            .map(|(name, declaration)| Row {
                name: name.clone(),
                declaration: declaration.clone(),
                requested: positions.contains_key(name),
            })
            .collect();
        let mut index: HashMap<String, usize> = rows
            .iter()
            .enumerate()
            .map(|(at, row)| (row.name.clone(), at))
            .collect();
        for name in requested {
            if index.contains_key(name) {
                continue;
            }
            index.insert(name.clone(), rows.len());
            rows.push(Row {
                name: name.clone(),
                declaration: Declaration::request(),
                requested: true,
            });
        }
        Self {
            rows,
            index,
            positions,
        }
    }

    pub fn shared(base: &Base, requested: &[String]) -> Arc<Self> {
        Arc::new(Self::new(base, requested))
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn get(&self, name: &str) -> Option<&Declaration> {
        self.index.get(name).map(|at| &self.rows[*at].declaration)
    }

    /// The name's place in the requests file.
    pub fn position(&self, name: &str) -> Option<usize> {
        self.positions.get(name).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yielded(name: &str, apex: &str) -> Yielded {
        Yielded {
            name: name.into(),
            apex: apex.into(),
        }
    }

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    type Said = (Option<Issuer>, DeclaredBy, Option<Reason>);

    fn said(declared: &Declared, name: &str) -> Said {
        let found = declared.get(name).unwrap();
        (found.issuer, found.declared_by, found.reason)
    }

    #[test]
    fn the_first_rule_that_applies_decides() {
        let apexes = [
            ("dns.example".to_owned(), Certificates::Dns01),
            ("web.example".to_owned(), Certificates::Http01),
            ("off.example".to_owned(), Certificates::None),
        ];
        let all = [
            yielded("dns.example", "dns.example"),
            yielded("web.example", "web.example"),
            yielded("*.web.example", "web.example"),
            yielded("off.example", "off.example"),
            yielded("block.web.example", "web.example"),
            yielded("pinned.web.example", "web.example"),
        ];
        let hosts = list(&["block.web.example", "pinned.web.example"]);
        let pin = list(&["pinned.web.example"]);
        let everything = list(&[
            "dns.example",
            "web.example",
            "*.web.example",
            "off.example",
            "block.web.example",
            "pinned.web.example",
            "free.example",
        ]);
        use DeclaredBy as By;
        for pinned in [true, false] {
            let base = Base::new(pinned.then_some(&pin[..]), &hosts, &all, &apexes);
            // Requesting every one of them changes only the undeclared one.
            let declared = Declared::new(&base, &everything);
            let dns = if pinned {
                (None, By::Domain, Some(Reason::NotInPin))
            } else {
                (Some(Issuer::Dns01), By::Domain, None)
            };
            assert_eq!(said(&declared, "dns.example"), dns);
            let both = if pinned {
                (Some(Issuer::Dns01), By::Pin, None)
            } else {
                (Some(Issuer::Manual), By::Cert, None)
            };
            assert_eq!(said(&declared, "pinned.web.example"), both);
            assert_eq!(
                said(&declared, "web.example"),
                (Some(Issuer::Http01), By::Domain, None)
            );
            assert_eq!(
                said(&declared, "*.web.example"),
                (None, By::Domain, Some(Reason::WildcardNeedsDns01))
            );
            assert_eq!(
                said(&declared, "off.example"),
                (None, By::Domain, Some(Reason::CertificatesNone))
            );
            assert_eq!(
                said(&declared, "block.web.example"),
                (Some(Issuer::Manual), By::Cert, None)
            );
            assert_eq!(
                said(&declared, "free.example"),
                (Some(Issuer::Http01), By::Request, None)
            );
            assert_eq!(declared.rows().len(), everything.len());
            assert!(declared.rows().iter().all(|row| row.requested));
            let want: &[&str] = if pinned {
                &["pinned.web.example"]
            } else {
                &["dns.example"]
            };
            assert_eq!(base.dns01_names(), want);
        }
    }

    #[test]
    fn only_the_issuers_own_words_act_for_a_name() {
        let declared = |issuer, declared_by| Declaration {
            issuer,
            declared_by,
            apex: None,
            reason: None,
        };
        use DeclaredBy as By;
        for (issuer, by, word) in [
            (Some(Issuer::Dns01), By::Pin, Some(Authority::Dns01)),
            (Some(Issuer::Dns01), By::Domain, Some(Authority::Dns01)),
            (Some(Issuer::Http01), By::Domain, Some(Authority::Http01)),
            (Some(Issuer::Http01), By::Request, Some(Authority::Request)),
            (Some(Issuer::Manual), By::Cert, None),
            (None, By::Domain, None),
        ] {
            assert_eq!(declared(issuer, by).word(), word, "{issuer:?} {by:?}");
        }
    }
}
