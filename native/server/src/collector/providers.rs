use super::{App, Result, entry, public_url};
use reqwest::{
    Client, ClientBuilder, Response,
    header::{HeaderMap, HeaderValue},
    redirect::Policy,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{collections::HashSet, net::SocketAddr, time::Duration};
use url::{Host, Url};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const READ_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RESPONSE: usize = 32 * 1024 * 1024;
const INVALID_RESPONSE: &str = "Invalid provider response";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Config {
    base: String,
    pub(super) env: String,
    #[serde(default)]
    allow_plain_http: bool,
    tls_name: Option<String>,
    #[serde(default)]
    endpoint: Value,
    suffix: Option<String>,
    site: Option<String>,
    #[serde(default)]
    overrides: Map<String, Value>,
}

pub(super) async fn client(
    connect: Duration,
    read: Duration,
    use_tls: bool,
) -> Result<ClientBuilder> {
    let mut builder = Client::builder()
        .no_proxy()
        .http1_only()
        .redirect(Policy::none())
        .referer(false)
        .retry(reqwest::retry::never())
        .connect_timeout(connect)
        .read_timeout(read)
        .timeout(connect + read);
    // Include an explicitly configured OpenSSL trust bundle for private CAs.
    if use_tls && let Some(path) = std::env::var_os("SSL_CERT_FILE") {
        let pem = tokio::fs::read(path)
            .await
            .map_err(|_| "Could not read TLS trust bundle")?;
        let certificates =
            reqwest::Certificate::from_pem_bundle(&pem).map_err(|_| "Invalid TLS trust bundle")?;
        for certificate in certificates {
            builder = builder.add_root_certificate(certificate);
        }
    }
    Ok(builder)
}

struct Provider {
    base: String,
    client: Client,
    headers: HeaderMap,
    tls_name: Option<String>,
}

impl Provider {
    async fn new(name: &str, cfg: &Config, secret: String) -> Result<Self> {
        let base = cfg.base.trim_end_matches('/');
        let url = public_url(base).ok_or("Invalid provider URL")?;
        if url.scheme() != "https" && !cfg.allow_plain_http {
            return Err("HTTPS required unless explicitly opted out");
        }
        let (header, credential) = match name {
            "portainer" | "unifi" => ("x-api-key", secret),
            "proxy" | "ha" => ("authorization", format!("Bearer {secret}")),
            "plex" => ("x-plex-token", secret),
            _ => return Err("Unknown provider"),
        };
        let mut credential =
            HeaderValue::from_str(&credential).map_err(|_| "Invalid provider credential")?;
        credential.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(header, credential);
        if name == "plex" {
            headers.insert("accept", HeaderValue::from_static("application/json"));
        }

        let tls_name = cfg.tls_name.as_deref().filter(|name| !name.is_empty());
        if tls_name.is_some() && url.scheme() != "https" {
            return Err("TLS hostname requires HTTPS");
        }
        let mut builder = client(CONNECT_TIMEOUT, READ_TIMEOUT, url.scheme() == "https").await?;
        if let Some(name) = tls_name {
            let host = Host::parse(name).map_err(|_| "Invalid TLS hostname")?;
            let host_header = HeaderValue::from_str(name).map_err(|_| "Invalid TLS hostname")?;
            if let Host::Domain(domain) = &host {
                if !valid_dns_name(domain) {
                    return Err("Invalid TLS hostname");
                }
                // Use the TLS name for SNI and certificate verification, but route to base.
                let addresses = resolve_base(&url).await?;
                builder = builder.resolve_to_addrs(domain, &addresses);
            } else if url.host().map(|host| host.to_owned()) != Some(host) {
                return Err("TLS hostname must be a DNS name when it differs from the base");
            }
            headers.insert("host", host_header);
        }

        Ok(Self {
            base: base.into(),
            client: builder
                .build()
                .map_err(|_| "Could not initialize provider HTTP client")?,
            headers,
            tls_name: tls_name.map(str::to_owned),
        })
    }

    async fn get(&self, path: &str) -> Result<Value> {
        // Joining a leading slash with Url::join would discard base's API prefix.
        let mut url =
            Url::parse(&format!("{}{path}", self.base)).map_err(|_| "Invalid provider URL")?;
        if let Some(name) = &self.tls_name {
            url.set_host(Some(name))
                .map_err(|_| "Invalid TLS hostname")?;
        }
        let response = self
            .client
            .get(url)
            .headers(self.headers.clone())
            .send()
            .await
            .map_err(|_| "Provider unavailable")?;
        if response.status().as_u16() != 200 {
            return Err("Provider not ready");
        }
        read_json(response).await
    }
}

fn valid_dns_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.trim_end_matches('.').split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

async fn resolve_base(url: &Url) -> Result<Vec<SocketAddr>> {
    let port = url.port_or_known_default().ok_or("Invalid provider URL")?;
    let addresses = match url.host().ok_or("Invalid provider URL")? {
        Host::Ipv4(ip) => vec![SocketAddr::new(ip.into(), port)],
        Host::Ipv6(ip) => vec![SocketAddr::new(ip.into(), port)],
        Host::Domain(host) => {
            tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host, port)))
                .await
                .map_err(|_| "Provider unavailable")?
                .map_err(|_| "Provider unavailable")?
                .collect()
        }
    };
    if addresses.is_empty() {
        return Err("Provider unavailable");
    }
    Ok(addresses)
}

async fn read_json(mut response: Response) -> Result<Value> {
    if response
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE as u64)
    {
        return Err("Provider response too large");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Could not read provider response")?
    {
        if bytes.len() + chunk.len() > MAX_RESPONSE {
            return Err("Provider response too large");
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID_RESPONSE)
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

fn preferred<'a>(
    values: impl IntoIterator<Item = &'a Value>,
    fallback: &'a str,
) -> Option<&'a str> {
    values
        .into_iter()
        .find(|value| truthy(value))
        .map_or(Some(fallback), Value::as_str)
}

fn override_for<'a>(overrides: &'a Map<String, Value>, key: &str) -> Result<Option<&'a Value>> {
    static MISSING: Value = Value::Null;
    match overrides.get(key) {
        None => Ok(Some(&MISSING)),
        Some(Value::Null) => Ok(None),
        Some(value) if value.is_object() => Ok(Some(value)),
        _ => Err("Invalid provider overrides"),
    }
}

pub(super) fn from_portainer(data: &Value, overrides: &Map<String, Value>) -> Result<Vec<App>> {
    let mut apps = Vec::new();
    for row in rows(data)? {
        if !row.is_object() {
            return Err(INVALID_RESPONSE);
        }
        let names = &row["Names"];
        if !truthy(names) {
            continue;
        }
        let key = names[0]
            .as_str()
            .ok_or(INVALID_RESPONSE)?
            .trim_start_matches('/');
        let Some(rule) = override_for(overrides, key)? else {
            continue;
        };
        let labels = &row["Labels"];
        let url = preferred(
            [&rule["url"], &labels["lumo.url"], &labels["homepage.href"]],
            "",
        );
        let name = preferred(
            [
                &rule["name"],
                &labels["lumo.name"],
                &labels["homepage.name"],
            ],
            key,
        );
        let category = preferred([&rule["category"], &labels["homepage.group"]], "Containers");
        let status = match row["State"].as_str() {
            Some("running") => "running",
            Some("dead" | "exited" | "paused") => "stopped",
            _ => "unknown",
        };
        if let Some(app) = entry("Portainer", name, url, category, status) {
            apps.push(app);
        }
    }
    Ok(apps)
}

fn title_label(name: &str) -> String {
    let mut beginning = true;
    name.bytes()
        .take_while(|&b| b != b'.')
        .map(|b| {
            let letter = if beginning { b.to_ascii_uppercase() } else { b };
            beginning = !b.is_ascii_alphabetic();
            char::from(letter)
        })
        .collect()
}

pub(super) fn from_proxy(
    data: &Value,
    suffix: &str,
    overrides: &Map<String, Value>,
) -> Result<Vec<App>> {
    if suffix.is_empty() {
        return Err("Declare the permitted DNS suffix");
    }
    let suffix = format!(".{suffix}");
    let mut apps = Vec::new();
    let mut seen = HashSet::new();
    for row in rows(data)? {
        if !row.is_object() {
            return Err(INVALID_RESPONSE);
        }
        if !truthy(&row["enabled"]) || truthy(&row["is_deleted"]) {
            continue;
        }
        let Some(domains) = row.get("domain_names") else {
            continue;
        };
        let scheme = if truthy(&row["certificate_id"]) {
            "https"
        } else {
            "http"
        };
        for raw in rows(domains)? {
            let lower = raw.as_str().ok_or(INVALID_RESPONSE)?.to_lowercase();
            let host = lower.trim_end_matches('.');
            if !host.ends_with(&suffix)
                || !host
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
                || !seen.insert(host.to_owned())
            {
                continue;
            }
            let Some(rule) = override_for(overrides, host)? else {
                continue;
            };
            let title = title_label(host);
            let name = rule.get("name").map_or(Some(title.as_str()), Value::as_str);
            let category = rule.get("category").map_or(Some("Services"), Value::as_str);
            let url = format!("{scheme}://{host}/");
            if let Some(app) = entry("Proxy", name, Some(&url), category, "unknown") {
                apps.push(app);
            }
        }
    }
    Ok(apps)
}

pub(super) fn count_home(states: &Value) -> Result<Map<String, Value>> {
    let states = rows(states)?;
    let mut lights = 0;
    for state in states {
        let entity = state["entity_id"].as_str().ok_or(INVALID_RESPONSE)?;
        if entity.starts_with("light.")
            && state.get("state").ok_or(INVALID_RESPONSE)?.as_str() == Some("on")
        {
            lights += 1;
        }
    }
    Ok(Map::from_iter([
        ("lights".into(), Value::from(lights)),
        ("entities".into(), Value::from(states.len())),
    ]))
}

fn rows(value: &Value) -> Result<&[Value]> {
    value.as_array().map(Vec::as_slice).ok_or(INVALID_RESPONSE)
}

async fn unifi(http: &Provider, site: Option<&str>) -> Result<Map<String, Value>> {
    let response = http.get("/sites").await?;
    let sites = rows(&response["data"])?;
    let site = site
        .filter(|site| !site.is_empty())
        .or_else(|| {
            if let [site] = sites {
                site["id"].as_str()
            } else {
                None
            }
        })
        .ok_or("Select a UniFi site")?;
    if !(1..=64).contains(&site.len())
        || !site
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("Select a UniFi site");
    }
    let mut metrics = Map::new();
    for key in ["clients", "devices"] {
        let data = http.get(&format!("/sites/{site}/{key}?limit=1")).await?;
        metrics.insert(
            key.into(),
            data.get("totalCount").ok_or(INVALID_RESPONSE)?.clone(),
        );
    }
    Ok(metrics)
}

fn endpoint(value: &Value) -> Result<i128> {
    let endpoint = match value {
        Value::String(id) => id.trim().parse::<i128>().ok(),
        Value::Bool(value) => Some(i128::from(*value)),
        Value::Number(id) => id
            .as_i64()
            .map(i128::from)
            .or_else(|| id.as_u64().map(i128::from))
            .or_else(|| {
                id.as_f64()
                    .filter(|id| id.abs() < i128::MAX as f64)
                    .map(|id| id as i128)
            }),
        _ => None,
    };
    endpoint.ok_or("Invalid Portainer endpoint")
}

pub(super) async fn collect(
    name: &str,
    cfg: &Config,
    secret: String,
) -> Result<(Vec<App>, Map<String, Value>)> {
    let http = Provider::new(name, cfg, secret).await?;
    let mut links = Vec::new();
    let mut metrics = Map::new();
    match name {
        "portainer" => {
            let endpoint = endpoint(&cfg.endpoint)?;
            let data = http
                .get(&format!(
                    "/api/endpoints/{endpoint}/docker/containers/json?all=1"
                ))
                .await?;
            links = from_portainer(&data, &cfg.overrides)?;
        }
        "proxy" => {
            let suffix = cfg
                .suffix
                .as_deref()
                .ok_or("Declare the permitted DNS suffix")?;
            let data = http.get("/api/nginx/proxy-hosts").await?;
            links = from_proxy(&data, suffix, &cfg.overrides)?;
        }
        "ha" => {
            metrics = count_home(&http.get("/api/states").await?)?;
            let config = http.get("/api/config").await?;
            metrics.insert(
                "version".into(),
                config.get("version").ok_or(INVALID_RESPONSE)?.clone(),
            );
        }
        "unifi" => metrics = unifi(&http, cfg.site.as_deref()).await?,
        "plex" => {
            let data = http.get("/status/sessions").await?;
            metrics.insert(
                "streams".into(),
                data["MediaContainer"]
                    .get("size")
                    .ok_or(INVALID_RESPONSE)?
                    .clone(),
            );
        }
        _ => return Err("Unknown provider"),
    }
    Ok((links, metrics))
}
