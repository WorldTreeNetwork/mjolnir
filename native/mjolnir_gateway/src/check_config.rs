//! `mjolnir-gateway check-config`: would a start accept this configuration?
//!
//! A start that cannot load its configuration exits, and every site goes with
//! it. A reload (SIGHUP) with the same bad file keeps the previous table, so
//! a rejected file can sit on disk unnoticed until the next restart (call
//! delivery review 2026-12-26, finding 3). Deploy and operator tooling runs
//! this before it installs a config file or restarts the service.
//!
//! It runs the loader the server runs ([`config::load`] /
//! [`config::load_toml_file`]: base file, drop-ins, validation) and then the
//! refusals `main` makes between loading and binding: no listener, ACME
//! without an email, token or name, a static certificate that does not load.
//! It never binds a socket, contacts ACME or writes state. What it cannot
//! see: a port already in use, and ACME issuance.
//!
//! Kept apart from the proxy and ingress code. The only shared code is the
//! loader and `TlsState::load`.

use std::path::Path;

use mjolnir_gateway::config::{self, LoadedConfig, LocalBackend};

/// First token of the success line. Tooling requires it AND exit status 0: a
/// binary without this command exits 2 from argument parsing and prints no
/// such line.
pub const OK_MARKER: &str = "MJOLNIR_GATEWAY_CONFIG_OK";

/// Validate. `Ok` is a one-line JSON summary; `Err` is why a start would refuse.
pub fn run(config_path: Option<&Path>, dropin_dir: Option<&Path>) -> Result<String, String> {
    let (path, dropins, loaded) = match config_path {
        Some(path) => {
            // An explicit file never falls back to the environment: a missing
            // proposed file is an error, not "valid".
            if !path.is_file() {
                return Err(format!("{} is not a file", path.display()));
            }
            let dropins = dropin_dir
                .map(Path::to_path_buf)
                .unwrap_or_else(|| config::config_d_dir(path));
            let loaded = config::load_toml_file(path, &dropins).map_err(|e| e.to_string())?;
            (path.to_path_buf(), dropins, loaded)
        }
        None => {
            if dropin_dir.is_some() {
                return Err("--config-d needs --config".into());
            }
            let path = config::resolve_config_path();
            let loaded = config::load(&path).map_err(|e| e.to_string())?;
            let dropins = config::config_d_dir(&path);
            (path, dropins, loaded)
        }
    };
    startup_refusal(&loaded)?;
    let unix_routes = loaded
        .routes
        .iter()
        .filter(|route| matches!(route.backend, LocalBackend::Unix(_)))
        .count();
    Ok(serde_json::json!({
        "config": path,
        "dropins": dropins,
        "source": format!("{:?}", loaded.source).to_lowercase(),
        "apexes": loaded.apexes.len(),
        "routes": loaded.routes.len(),
        "unix_routes": unix_routes,
    })
    .to_string())
}

/// The refusals `main` makes after a successful load and before it binds.
/// Same conditions, same order, same wording.
fn startup_refusal(loaded: &LoadedConfig) -> Result<(), String> {
    if loaded.listen.is_none() && loaded.listen_tls.is_none() && loaded.quic.is_none() {
        return Err("no listeners configured".into());
    }
    if loaded.acme.enabled {
        if loaded.acme.email.is_empty() {
            return Err("[acme].email is required when ACME is enabled".into());
        }
        config::load_cloudflare_token(loaded).map_err(|e| format!("cloudflare token: {e}"))?;
        if loaded.effective_acme_domains().is_empty() {
            return Err("[acme].domains is empty after SAN auto-derivation".into());
        }
    } else if loaded.listen_tls.is_some() || loaded.quic.is_some() {
        let cert = loaded
            .tls_cert_path
            .clone()
            .ok_or("tls_listen set but no [tls].cert configured and ACME disabled")?;
        let key = loaded
            .tls_key_path
            .clone()
            .ok_or("tls_listen set but no [tls].key configured and ACME disabled")?;
        super::TlsState::load(
            cert,
            key,
            loaded.tls_session_cache,
            loaded.tls_expiry_fail(),
        )
        .map_err(|e| format!("static TLS certificate: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    const BASE: &str = r#"
listen = "127.0.0.1:0"

[[domain]]
suffix = "calls.example.org"
fallthrough = "none"

[[domain]]
suffix = "vm.example.net"
"#;
    const CALL_ROUTE: &str = r#"
[[route]]
apex = "calls.example.org"
subdomain = "call"
backend = "unix:/run/mjolnir-call/ingress.sock"
require_tls = true
"#;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "mjolnir-gateway-check-{}-{}",
                name,
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("gateway.d")).unwrap();
            Dir(dir)
        }
        fn base(&self, text: &str) -> PathBuf {
            let path = self.0.join("gateway.toml");
            fs::write(&path, text).unwrap();
            path
        }
        fn dropin(&self, name: &str, text: &str) {
            fs::write(self.0.join("gateway.d").join(name), text).unwrap();
        }
        fn check(&self, base: &Path) -> Result<String, String> {
            run(Some(base), Some(&self.0.join("gateway.d")))
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_valid_merged_config_reports_what_it_loaded() {
        let dir = Dir::new("valid");
        let base = dir.base(&format!("{BASE}{CALL_ROUTE}"));
        dir.dropin(
            "routes.toml",
            "[[route]]\napex = \"vm.example.net\"\nsubdomain = \"app\"\nbackend = \"10.0.0.9:3000\"\n",
        );
        let summary: serde_json::Value = serde_json::from_str(&dir.check(&base).unwrap()).unwrap();
        assert_eq!(summary["source"], "toml");
        assert_eq!(summary["apexes"], 2);
        assert_eq!(summary["routes"], 2);
        assert_eq!(summary["unix_routes"], 1);
        assert_eq!(summary["config"], base.to_str().unwrap());
    }

    // Finding 3: a generated TCP route on the protected key. A reload keeps
    // the old table; the next start would exit. The check has to say so.
    #[test]
    fn a_dropin_route_on_the_protected_key_is_refused() {
        let dir = Dir::new("conflict");
        let base = dir.base(&format!("{BASE}{CALL_ROUTE}"));
        assert!(dir.check(&base).is_ok());
        dir.dropin(
            "routes.toml",
            "[[route]]\napex = \"calls.example.org\"\nsubdomain = \"call\"\nbackend = \"10.0.0.9:3000\"\n",
        );
        let err = dir.check(&base).unwrap_err();
        assert!(err.contains("conflicts with a unix route"), "{err}");
    }

    #[test]
    fn a_malformed_protected_route_is_refused_in_base_and_in_a_dropin() {
        let dir = Dir::new("malformed");
        let no_tls = CALL_ROUTE.replace("require_tls = true\n", "");
        let base = dir.base(&format!("{BASE}{no_tls}"));
        let err = dir.check(&base).unwrap_err();
        assert!(err.contains("requires require_tls = true"), "{err}");

        let base = dir.base(BASE);
        assert!(dir.check(&base).is_ok());
        dir.dropin("x.toml", "[route]\nbackend = \"unix:/run/x/y.sock\"\n");
        let err = dir.check(&base).unwrap_err();
        assert!(err.contains("failed schema checks"), "{err}");
    }

    // What the listener-stripping trick in the old runbook could not tell
    // apart from success: both exited 1.
    #[test]
    fn startup_refusals_after_a_clean_load_are_refused_too() {
        let dir = Dir::new("startup");
        let no_listener = BASE.replace("listen = \"127.0.0.1:0\"\n", "");
        let err = dir.check(&dir.base(&no_listener)).unwrap_err();
        assert_eq!(err, "no listeners configured");

        let tls = format!("listen_tls = \"127.0.0.1:0\"\n{BASE}");
        let err = dir.check(&dir.base(&tls)).unwrap_err();
        // The loader already refuses this one; either wording names the cert.
        assert!(err.contains("[tls].cert"), "{err}");

        let missing = dir.0.join("missing.pem");
        let tls = format!(
            "listen_tls = \"127.0.0.1:0\"\n{BASE}\n[tls]\ncert = {missing:?}\nkey = {missing:?}\n"
        );
        let err = dir.check(&dir.base(&tls)).unwrap_err();
        assert!(err.starts_with("static TLS certificate:"), "{err}");

        let acme = format!("listen_tls = \"127.0.0.1:0\"\n{BASE}\n[acme]\nenabled = true\n");
        let err = dir.check(&dir.base(&acme)).unwrap_err();
        assert!(err.contains("email"), "{err}");
    }

    #[test]
    fn a_missing_or_unparseable_file_is_an_error_not_an_environment_fallback() {
        let dir = Dir::new("missing");
        let err = dir.check(&dir.0.join("absent.toml")).unwrap_err();
        assert!(err.contains("is not a file"), "{err}");
        assert!(dir.check(&dir.base("listen = [")).is_err());
        assert!(dir.check(&dir.base("listen = \"127.0.0.1:0\"\n")).is_err());
        assert_eq!(
            run(None, Some(&dir.0)).unwrap_err(),
            "--config-d needs --config"
        );
    }

    // The check must agree with the loader a start uses, file for file.
    #[test]
    fn it_accepts_and_refuses_exactly_what_the_loader_does() {
        let dir = Dir::new("agree");
        let cases = [
            format!("{BASE}{CALL_ROUTE}"),
            format!("{BASE}{CALL_ROUTE}{CALL_ROUTE}"),
            format!(
                "{BASE}{}",
                CALL_ROUTE.replace("calls.example.org", "other.example.org")
            ),
            BASE.to_string(),
            "[[domain]]\nsuffix = \"*.example.org\"\n".to_string(),
        ];
        for text in cases {
            let base = dir.base(&text);
            let loader = config::load_toml_file(&base, &dir.0.join("gateway.d"));
            // Every case has a plain listener and no TLS, so the loader alone decides.
            if text.contains("listen = ") {
                assert_eq!(dir.check(&base).is_ok(), loader.is_ok(), "{text}");
            } else {
                assert!(dir.check(&base).is_err());
            }
        }
    }
}
