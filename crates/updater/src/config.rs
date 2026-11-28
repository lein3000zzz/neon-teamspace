//! What `neon-updater serve` reads from its environment.

use std::fmt;
use std::net::SocketAddr;

use anyhow::{Context as _, anyhow, bail};

use crate::server::Token;

/// The token the server sends, at least 32 characters.
pub const TOKEN_VAR: &str = "NEON_UPDATER_TOKEN";
/// The address to listen on.
pub const ADDR_VAR: &str = "NEON_UPDATER_ADDR";
/// The Compose services to update, separated by commas.
pub const SERVICES_VAR: &str = "NEON_UPDATER_SERVICES";
/// The stack's Compose project, the updater's own unless set.
pub const PROJECT_VAR: &str = "NEON_UPDATER_PROJECT";
/// The image an update runs in, the updater's own unless set.
pub const IMAGE_VAR: &str = "NEON_UPDATER_IMAGE";
/// Whether an update checks the images' signatures, true unless set to false.
pub const VERIFY_VAR: &str = "NEON_UPDATER_VERIFY";
/// The proxy variables an update's container gets, for cosign: each name in capitals, which
/// wins, then in lowercase.
pub const PROXY_VARS: [[&str; 2]; 3] = [
    ["HTTPS_PROXY", "https_proxy"],
    ["HTTP_PROXY", "http_proxy"],
    ["NO_PROXY", "no_proxy"],
];

const DEFAULT_ADDR: &str = "0.0.0.0:8080";
const DEFAULT_SERVICES: &str = "server,web";

/// The settings of `neon-updater serve`.
#[derive(Debug, Clone)]
pub struct ServeConfig {
    pub token: Token,
    pub addr: SocketAddr,
    pub services: Vec<String>,
    pub project: Option<String>,
    pub image: Option<String>,
    pub verify: bool,
    /// The proxy variables set, each under its name in capitals, as [`PROXY_VARS`] reads
    /// them.
    pub proxy: ProxyEnv,
}

/// Proxy variables, each name in capitals with its value, which [`fmt::Debug`] shows by name
/// alone, as a proxy's URL may hold a password.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProxyEnv(Vec<(String, String)>);

impl ProxyEnv {
    #[must_use]
    pub fn new(vars: Vec<(String, String)>) -> Self {
        Self(vars)
    }

    /// The names and their values.
    #[must_use]
    pub fn vars(&self) -> &[(String, String)] {
        &self.0
    }

    /// The names, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for ProxyEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.names()).finish()
    }
}

impl ServeConfig {
    /// Reads the process's environment.
    ///
    /// # Errors
    ///
    /// When a variable's value is not one the updater takes, or the token is missing or too
    /// short.
    pub fn from_env() -> anyhow::Result<Self> {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    /// Reads the variables `var` gives. A blank variable counts as unset.
    ///
    /// # Errors
    ///
    /// As [`ServeConfig::from_env`].
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let get = |name: &str| var(name).filter(|value| !value.trim().is_empty());

        let token = get(TOKEN_VAR).ok_or_else(|| {
            anyhow!("{TOKEN_VAR} is not set: the updater serves only the holder of its token")
        })?;
        let token = Token::new(token.trim()).context(TOKEN_VAR)?;

        let addr = get(ADDR_VAR).unwrap_or_else(|| DEFAULT_ADDR.to_owned());
        let addr = addr
            .trim()
            .parse()
            .with_context(|| format!("{ADDR_VAR}: {addr:?} is not an address and a port"))?;

        let services: Vec<String> = get(SERVICES_VAR)
            .unwrap_or_else(|| DEFAULT_SERVICES.to_owned())
            .split(',')
            .map(str::trim)
            .filter(|service| !service.is_empty())
            .map(str::to_owned)
            .collect();
        if services.is_empty() {
            bail!("{SERVICES_VAR} names no service");
        }
        if let Some(bad) = services.iter().find(|service| !is_service_name(service)) {
            bail!("{SERVICES_VAR}: {bad:?} is not a Compose service's name");
        }

        let project = get(PROJECT_VAR).map(|project| project.trim().to_owned());
        if let Some(bad) = project
            .as_deref()
            .filter(|project| !is_project_name(project))
        {
            bail!("{PROJECT_VAR}: {bad:?} is not a Compose project's name");
        }
        let image = get(IMAGE_VAR).map(|image| image.trim().to_owned());
        if let Some(bad) = image.as_deref().filter(|image| image.starts_with('-')) {
            bail!("{IMAGE_VAR}: {bad:?} is not an image");
        }

        let verify = match get(VERIFY_VAR) {
            None => true,
            Some(value) => match value.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                _ => bail!("{VERIFY_VAR}: {value:?} is neither true nor false"),
            },
        };

        // Passed on as they are: cosign reads them, not the updater.
        let proxy = ProxyEnv::new(
            PROXY_VARS
                .iter()
                .filter_map(|[upper, lower]| {
                    get(upper)
                        .or_else(|| get(lower))
                        .map(|value| ((*upper).to_owned(), value.trim().to_owned()))
                })
                .collect(),
        );

        Ok(Self {
            token,
            addr,
            services,
            project,
            image,
            verify,
            proxy,
        })
    }
}

/// A Compose service's name: a letter or digit, then letters, digits, `_`, `.` and `-`.
fn is_service_name(name: &str) -> bool {
    name.bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// A Compose project's name: a lowercase letter or digit, then those, `_` and `-`.
fn is_project_name(name: &str) -> bool {
    name.bytes()
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const TOKEN: &str = "test-token-not-a-secret-0123456789";

    fn read(vars: &[(&str, &str)]) -> anyhow::Result<ServeConfig> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        ServeConfig::from_vars(|name| vars.get(name).cloned())
    }

    #[test]
    fn defaults() {
        let config = read(&[(TOKEN_VAR, TOKEN)]).unwrap();
        assert!(config.token.matches(TOKEN));
        assert_eq!(config.addr, "0.0.0.0:8080".parse().unwrap());
        assert_eq!(config.services, ["server", "web"]);
        assert_eq!(config.project, None);
        assert_eq!(config.image, None);
        assert!(config.verify);
        assert!(config.proxy.is_empty());
    }

    #[test]
    fn the_proxy_variables_set_are_kept_under_their_names_in_capitals() {
        let config = read(&[
            (TOKEN_VAR, TOKEN),
            ("HTTPS_PROXY", " http://neon:secret@192.168.1.10:3128 "),
            ("https_proxy", "http://lower:3128"),
            ("http_proxy", "http://192.168.1.10:3128"),
            ("NO_PROXY", ""),
            ("no_proxy", "localhost,127.0.0.1"),
        ])
        .unwrap();
        assert_eq!(
            config.proxy.vars(),
            [
                (
                    "HTTPS_PROXY".to_owned(),
                    "http://neon:secret@192.168.1.10:3128".to_owned()
                ),
                (
                    "HTTP_PROXY".to_owned(),
                    "http://192.168.1.10:3128".to_owned()
                ),
                ("NO_PROXY".to_owned(), "localhost,127.0.0.1".to_owned()),
            ],
            "the uppercase name wins, a blank one is unset"
        );
        let shown = format!("{config:?}");
        assert!(
            shown.contains(r#"proxy: ["HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY"]"#),
            "{shown}"
        );
        assert!(!shown.contains("secret"), "{shown}");

        let blank = read(&[(TOKEN_VAR, TOKEN), ("HTTPS_PROXY", " "), ("NO_PROXY", "")]).unwrap();
        assert!(blank.proxy.is_empty());
    }

    #[test]
    fn every_variable() {
        let config = read(&[
            (TOKEN_VAR, TOKEN),
            (ADDR_VAR, "127.0.0.1:9000"),
            (SERVICES_VAR, " server , web,, worker "),
            (PROJECT_VAR, "neon-prod"),
            (
                IMAGE_VAR,
                "ghcr.io/lein3000zzz/neon-teamspace-updater:0.2.0",
            ),
            (VERIFY_VAR, "False"),
        ])
        .unwrap();
        assert_eq!(config.addr, "127.0.0.1:9000".parse().unwrap());
        assert_eq!(config.services, ["server", "web", "worker"]);
        assert_eq!(config.project.as_deref(), Some("neon-prod"));
        assert_eq!(
            config.image.as_deref(),
            Some("ghcr.io/lein3000zzz/neon-teamspace-updater:0.2.0")
        );
        assert!(!config.verify);

        let blank = read(&[(TOKEN_VAR, TOKEN), (SERVICES_VAR, " "), (VERIFY_VAR, "")]).unwrap();
        assert_eq!(blank.services, ["server", "web"], "blank is unset");
        assert!(blank.verify);
    }

    #[test]
    fn refuses_to_start_without_a_long_token() {
        let error = read(&[]).unwrap_err();
        assert!(
            error
                .to_string()
                .starts_with("NEON_UPDATER_TOKEN is not set"),
            "{error}"
        );
        let error = read(&[(TOKEN_VAR, "test-token-of-31-characters-xyz")]).unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "NEON_UPDATER_TOKEN: the token must be at least 32 characters, such as the output of openssl rand -hex 32"
        );
    }

    #[test]
    fn refuses_values_it_cannot_use() {
        for (var, value) in [
            (ADDR_VAR, ":8080"),
            (SERVICES_VAR, ","),
            (SERVICES_VAR, "server,--file=/etc/passwd"),
            (SERVICES_VAR, "server web"),
            (PROJECT_VAR, "Neon"),
            (PROJECT_VAR, "-p"),
            (IMAGE_VAR, "--privileged"),
            (VERIFY_VAR, "maybe"),
        ] {
            let error = read(&[(TOKEN_VAR, TOKEN), (var, value)]).unwrap_err();
            assert!(error.to_string().starts_with(var), "{var}={value}: {error}");
        }
    }
}
