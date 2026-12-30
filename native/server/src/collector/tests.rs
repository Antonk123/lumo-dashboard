use super::*;
use serde_json::json;
use std::{
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
};

struct Fixture {
    address: SocketAddr,
    requests: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Fixture {
    async fn start(routes: impl IntoIterator<Item = (&'static str, &'static str, Value)>) -> Self {
        let routes: HashMap<_, _> = routes
            .into_iter()
            .map(|(path, headers, body)| (path, (headers, body.to_string())))
            .collect();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let mut buf = [0; 1024];
                while !bytes.ends_with(b"\r\n\r\n") {
                    let size = stream.read(&mut buf).await.unwrap();
                    assert!(size > 0 && bytes.len() < 8192);
                    bytes.extend_from_slice(&buf[..size]);
                }
                let request = String::from_utf8(bytes).unwrap();
                let path = request.split_whitespace().nth(1).unwrap();
                let (headers, body) = routes
                    .get(path)
                    .map_or(("404 Not Found", ""), |(h, b)| (*h, b.as_str()));
                log.lock().unwrap().push(request);
                let response = format!(
                    "HTTP/1.1 {headers}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        Self {
            address,
            requests,
            task,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    fn log(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[test]
fn public_links_exclude_credentials_and_special_urls() {
    for link in [
        "https://u:p@box/",
        "https://a/?key=q",
        "https://host/#x",
        "ftp://example.test",
        "javascript:void(0)",
        "https://example.test/a b",
        r"http://example.test\@other/",
        "http://host:99999",
        "http://host:0",
        "http:///missing-authority",
    ] {
        assert!(public_url(link).is_none(), "{link}");
    }
    assert!(public_url("https://files.example.test:8080/photos").is_some());
    assert_eq!(
        [200, 302, 401, 403, 404, 502].map(health),
        ["up", "up", "protected", "protected", "down", "down"]
    );
}

#[tokio::test]
async fn configured_providers_and_explicit_checks_only() {
    let fixture = Fixture::start([
        (
            "/api/endpoints/2/docker/containers/json?all=1",
            "200 OK",
            json!([
                {"Names": ["/photos"], "State": "running", "Labels": {
                    "homepage.href": "https://photos.example.test/", "secret": "never-emit"
                }},
                {"Names": ["/agent"], "Ports": [{"PublicPort": 1234}]},
                {"Names": ["/hidden"], "Labels": {"lumo.url": "https://hidden.example.test/"}}
            ]),
        ),
        (
            "/api/nginx/proxy-hosts",
            "200 OK",
            json!([
                {"enabled": 1, "certificate_id": 1, "domain_names": [
                    "Files.example.test.", "files.example.test", "*.example.test", "outside.test",
                    "ignored.example.test"
                ], "advanced_config": "never-emit"},
                {"enabled": 0, "domain_names": ["off.example.test"]},
                {"enabled": 1, "is_deleted": 1, "domain_names": ["deleted.example.test"]}
            ]),
        ),
        (
            "/api/states",
            "200 OK",
            json!([
                {"entity_id": "light.a", "state": "on", "attributes": {"name": "never-emit"}},
                {"entity_id": "light.b", "state": "unavailable"},
                {"entity_id": "switch.a", "state": "on"}
            ]),
        ),
        (
            "/api/config",
            "200 OK",
            json!({"version": "2026.1", "location_name": "never-emit"}),
        ),
        (
            "/network/v1/sites",
            "200 OK",
            json!({"data": [{"id": "test-site"}]}),
        ),
        (
            "/network/v1/sites/test-site/clients?limit=1",
            "200 OK",
            json!({"totalCount": 7}),
        ),
        (
            "/network/v1/sites/test-site/devices?limit=1",
            "200 OK",
            json!({"totalCount": 2}),
        ),
        (
            "/status/sessions",
            "200 OK",
            json!({"MediaContainer": {"size": 0, "Metadata": ["never-emit"]}}),
        ),
        ("/approved", "403 Forbidden", Value::Null),
        (
            "/moved",
            "302 Found\r\nLocation: /must-not-follow",
            Value::Null,
        ),
    ])
    .await;
    let base = fixture.url("");
    let approved = fixture.url("/approved");
    let moved = fixture.url("/moved");
    let config = serde_json::from_value(json!({
        "providers": {
            "portainer": {"base": base, "env": "PORTAINER", "allowPlainHttp": true,
                "endpoint": "2", "overrides": {"photos": {"name": "Custom", "url": approved}, "hidden": null}},
            "proxy": {"base": base, "env": "PROXY", "allowPlainHttp": true,
                "suffix": "example.test", "overrides": {"ignored.example.test": null}},
            "ha": {"base": base, "env": "HA", "allowPlainHttp": true},
            "unifi": {"base": fixture.url("/network/v1/"), "env": "UNIFI", "allowPlainHttp": true},
            "plex": {"base": base, "env": "PLEX", "allowPlainHttp": true}
        },
        "links": [
            {"name": "  Manual  ", "url": approved},
            {"name": "Redirect", "url": moved},
            {"name": "Unchecked", "url": fixture.url("/must-not-check")}
        ],
        "check": [approved, approved, moved, fixture.url("/not-in-catalog"), "https://never.example.test/"]
    })).unwrap();
    let output = serde_json::to_value(
        collect(config, |name| Ok(format!("fixture-{name}")))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        output["metrics"],
        json!({"lights": 1, "entities": 3, "version": "2026.1", "clients": 7, "devices": 2, "streams": 0})
    );
    assert_eq!(
        output["apps"],
        json!([
            {"source": "Manual", "name": "Manual", "url": approved, "category": "Other", "status": "protected"},
            {"source": "Manual", "name": "Redirect", "url": moved, "category": "Other", "status": "up"},
            {"source": "Manual", "name": "Unchecked", "url": fixture.url("/must-not-check"), "category": "Other", "status": "unknown"},
            {"source": "Portainer", "name": "Custom", "url": approved, "category": "Containers", "status": "protected"},
            {"source": "Proxy", "name": "Files", "url": "https://files.example.test/", "category": "Services", "status": "unknown"}
        ])
    );
    let serialized = output.to_string();
    assert!(!serialized.contains("never-emit") && !serialized.contains("fixture-"));

    let log = fixture.log();
    assert_eq!(log.len(), 10);
    for (path, header, token) in [
        ("/api/endpoints/", "x-api-key", "fixture-PORTAINER"),
        (
            "/api/nginx/proxy-hosts",
            "authorization",
            "Bearer fixture-PROXY",
        ),
        ("/api/states", "authorization", "Bearer fixture-HA"),
        ("/api/config", "authorization", "Bearer fixture-HA"),
        ("/network/v1/sites", "x-api-key", "fixture-UNIFI"),
        ("/status/sessions", "x-plex-token", "fixture-PLEX"),
    ] {
        let request = log
            .iter()
            .find(|line| line.starts_with(&format!("GET {path}")))
            .unwrap();
        assert!(request.contains(&format!("\r\n{header}: {token}\r\n")));
    }
    assert!(
        log.iter()
            .any(|request| request.contains("\r\naccept: application/json\r\n"))
    );
    for path in ["/approved", "/moved"] {
        let request = log
            .iter()
            .find(|line| line.starts_with(&format!("GET {path} ")))
            .unwrap();
        for header in [
            "authorization:",
            "x-api-key:",
            "x-plex-token:",
            "cookie:",
            "fixture-",
        ] {
            assert!(!request.contains(header));
        }
    }
}

#[tokio::test]
async fn provider_errors_are_generic_and_do_not_redirect() {
    let fixture = Fixture::start([(
        "/status/sessions",
        "301 Moved Permanently\r\nLocation: /private",
        json!({"secret": "never-emit"}),
    )])
    .await;
    for (allow_http, tls_name, expected) in [
        (false, None, "HTTPS required unless explicitly opted out"),
        (
            true,
            Some("tls.example.test"),
            "TLS hostname requires HTTPS",
        ),
        (true, None, "Provider not ready"),
    ] {
        let config = serde_json::from_value(json!({
            "providers": {"plex": {"base": fixture.url(""), "env": "PRIVATE_LABEL",
                "allowPlainHttp": allow_http, "tlsName": tls_name}}
        }))
        .unwrap();
        let error = collect(config, |_| Ok("never-emit".into()))
            .await
            .unwrap_err();
        assert_eq!(error, expected);
    }
    assert_eq!(fixture.log().len(), 1);
}

#[tokio::test]
async fn malformed_site_and_check_limits_fail_before_probing() {
    let fixture = Fixture::start([(
        "/sites",
        "200 OK",
        json!({"data": [{"id": "one"}, {"id": "two"}]}),
    )])
    .await;
    for site in [None, Some("../not-allowed")] {
        let config = serde_json::from_value(json!({
            "providers": {"unifi": {"base": fixture.url(""), "env": "UNIFI", "allowPlainHttp": true, "site": site}}
        })).unwrap();
        assert_eq!(
            collect(config, |_| Ok("fixture".into())).await.unwrap_err(),
            "Select a UniFi site"
        );
    }
    let targets: Vec<_> = (0..=MAX_CHECKS)
        .map(|i| fixture.url(&format!("/{i}")))
        .collect();
    let mut apps: Vec<_> = targets
        .iter()
        .filter_map(|url| entry("Manual", Some("Check"), Some(url), Some("Other"), "unknown"))
        .collect();
    assert_eq!(
        check_urls(&mut apps, &targets).await,
        Err("Too many HTTP checks")
    );
    assert_eq!(fixture.log().len(), 2);
}

#[tokio::test]
async fn volume_projection_and_cli_publish_preserve_previous_snapshot_on_error() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let start = crate::now_ms();
    let config = path.join("collector.json");
    let mut volumes: Vec<_> = (0..6)
        .map(|i| json!({"name": "Media", "id": format!("vol-{i}"), "path": path}))
        .collect();
    for invalid_id in [Value::Null, json!("local"), json!("bad id")] {
        volumes.push(json!({"name": "Private location", "id": invalid_id, "path": path}));
    }
    let args = [
        config.to_str().unwrap().to_owned(),
        path.to_str().unwrap().to_owned(),
    ];
    std::fs::write(&config, json!({"volumes": volumes}).to_string()).unwrap();
    cli(&args).await.unwrap();
    let feed = path.join("discovery.json");
    assert_eq!(feed.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let previous = std::fs::read(&feed).unwrap();
    let snapshot: Value = serde_json::from_slice(&previous).unwrap();
    assert_eq!(snapshot["version"], 1);
    assert!(snapshot["at"].as_u64().unwrap() >= start);
    let disks = snapshot["disks"].as_array().unwrap();
    assert_eq!(disks.len(), 6);
    assert_eq!(disks[5]["id"], "vol-5");
    assert!(
        disks
            .iter()
            .all(|disk| disk["total"].as_u64().unwrap() > 0 && disk.get("path").is_none())
    );

    std::fs::write(&config, b"{\"private-setting\":").unwrap();
    assert_eq!(
        cli(&args).await.unwrap_err(),
        "Snapshot not replaced: Invalid configuration"
    );
    assert_eq!(std::fs::read(&feed).unwrap(), previous);

    let raw = format!("https://example.test/{}", "a".repeat(1000));
    let make_apps = |size| {
        (0..size)
            .filter_map(|_| entry("Manual", Some("Name"), Some(&raw), Some("Other"), "unknown"))
            .collect()
    };
    assert_eq!(
        super::snapshot(make_apps(MAX_LINKS + 1), Map::new(), vec![]).unwrap_err(),
        "Too many links"
    );
    let oversized = super::snapshot(make_apps(MAX_LINKS), Map::new(), vec![]).unwrap();
    assert_eq!(publish(path, &oversized), Err("Feed too large"));
    assert_eq!(std::fs::read(&feed).unwrap(), previous);
    assert_eq!(path.read_dir().unwrap().count(), 2);
}

#[test]
fn metric_allowlist_checks_integer_and_version_types() {
    let metrics = json!({
        "streams": 0, "devices": -1, "plays": 2.0, "entities": true, "clients": "1",
        "version": "2026.1", "label": "never-emit"
    });
    let data = snapshot(vec![], metrics.as_object().unwrap().clone(), vec![]).unwrap();
    assert_eq!(
        serde_json::to_value(data.metrics).unwrap(),
        json!({"streams": 0, "version": "2026.1"})
    );
}

#[tokio::test]
async fn interval_reloads_config_and_recovers_after_errors() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let config = path.join("collector.json");
    let feed = path.join("discovery.json");
    let args = [
        config.to_str().unwrap().to_owned(),
        path.to_str().unwrap().to_owned(),
        "--interval".into(),
        "1".into(),
    ];
    std::fs::write(&config, b"{}").unwrap();
    let invalid_args = [
        args[0].clone(),
        args[1].clone(),
        "--interval".into(),
        "0".into(),
    ];
    assert_eq!(
        cli(&invalid_args).await.unwrap_err(),
        "Interval must be a positive number of seconds"
    );
    let task = tokio::spawn(async move { cli(&args).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !feed.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let previous = std::fs::read(&feed).unwrap();
        let replace_config = |bytes: &[u8]| {
            let staged = path.join("config-next.json");
            std::fs::write(&staged, bytes).unwrap();
            std::fs::rename(staged, &config).unwrap();
        };
        replace_config(b"invalid");
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(std::fs::read(&feed).unwrap(), previous);
        replace_config(br#"{"links":[{"name":"Local fixture","url":"https://example.test/"}]}"#);
        loop {
            let bytes = std::fs::read(&feed).unwrap();
            if bytes != previous {
                let result: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(result["apps"][0]["name"], "Local fixture");
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
}
