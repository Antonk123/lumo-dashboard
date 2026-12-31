"""Optional out-of-process operator adapter. Python 3.11+, urllib3 2.x; not in the web image."""

import argparse
import concurrent.futures
import json
import os
import re
import tempfile
import time
from pathlib import Path
from urllib.parse import urlsplit


def public_url(url):
    if (
        not isinstance(url, str)
        or len(url) > 1024
        or re.search(r"[?#@\\\s{}\x00-\x1f]", url)
    ):
        return False
    try:
        u = urlsplit(url)
        return u.scheme in ("https", "http") and bool(u.hostname) and u.port != 0
    except ValueError:
        return False


def entry(source, name, url, category="Other", status="unknown"):
    if not (
        public_url(url)
        and isinstance(name, str)
        and name.strip()
        and isinstance(category, str)
    ):
        return None
    return {
        "source": source,
        "name": name.strip()[:48],
        "url": url,
        "category": category[:36],
        "status": status,
    }


def from_portainer(rows, overrides):
    out = []
    for c in rows:
        names = c.get("Names") or []
        if not names:
            continue
        key = names[0].lstrip("/")
        labels = c.get("Labels") or {}
        config = overrides.get(key, {})
        if config is None:
            continue
        # A published port is not a declaration of a web UI. No automatic port guessing.
        url = config.get("url") or labels.get("lumo.url") or labels.get("homepage.href")
        name = (
            config.get("name")
            or labels.get("lumo.name")
            or labels.get("homepage.name")
            or key
        )
        category = (
            config.get("category") or labels.get("homepage.group") or "Containers"
        )
        state = c.get("State")
        status = (
            "running"
            if state == "running"
            else "stopped"
            if state in ("dead", "exited", "paused")
            else "unknown"
        )
        item = entry("Portainer", name, url, category, status)
        if item:
            out.append(item)
    return out


def from_proxy(rows, suffix, overrides):
    out, seen = [], set()
    if not suffix:
        raise ValueError("Declare the permitted DNS suffix")
    for host in rows:
        if not host.get("enabled") or host.get("is_deleted"):
            continue
        for raw in host.get("domain_names", []):
            name = raw.lower().rstrip(".")
            if (
                name in seen
                or not re.fullmatch(r"[a-z0-9][a-z0-9.\-]*", name)
                or not name.endswith("." + suffix)
            ):
                continue
            seen.add(name)
            rule = overrides.get(name, {})
            if rule is None:
                continue
            scheme = "https" if host.get("certificate_id") else "http"
            item = entry(
                "Proxy",
                rule.get("name", name.split(".")[0].title()),
                f"{scheme}://{name}/",
                rule.get("category", "Services"),
            )
            if item:
                out.append(item)
    return out


def count_home(states):
    return {
        "lights": sum(
            s["entity_id"].startswith("light.") and s["state"] == "on" for s in states
        ),
        "entities": len(states),
    }


def health(code):
    if code in (401, 403):
        return "protected"
    return "up" if 200 <= code < 400 else "down"


def snapshot(apps, metrics, disks):
    counts = {
        k: v
        for k, v in metrics.items()
        if k in ("streams", "plays", "lights", "entities", "clients", "devices")
        and type(v) is int
        and v >= 0
    }
    if re.fullmatch(r"[0-9][0-9.]{1,22}", str(metrics.get("version"))):
        counts["version"] = str(metrics["version"])
    usage = [
        {
            "name": d["name"][:32], "free": d["free"], "total": d["total"],
            **({"id": d["id"]} if "id" in d else {}),
        }
        for d in disks[:64]
        if type(d.get("free")) is int
        and type(d.get("total")) is int
        and 0 <= d["free"] <= d["total"]
        and d["total"] > 0
        and ("id" not in d or (isinstance(d["id"], str) and d["id"] != "local"
             and re.fullmatch(r"[a-zA-Z0-9_-]{1,64}", d["id"])))
    ]
    result = []
    for a in apps:
        if not a or a.get("source") not in ("Proxy", "Portainer", "Homepage", "Manual"):
            continue
        state = a.get("status")
        item = entry(
            a["source"],
            a.get("name"),
            a.get("url"),
            a.get("category", "Other"),
            state
            if state in ("up", "protected", "down", "running", "stopped")
            else "unknown",
        )
        if item:
            result.append(item)
    if len(result) > 500:
        raise ValueError("Too many links")
    return {
        "version": 1,
        "at": int(time.time() * 1000),
        "apps": result,
        "metrics": counts,
        "disks": usage,
    }


def request(cfg, path, headers, *, image=False):
    """Use operator-defined endpoints only. Never follow redirects with credentials."""
    import urllib3

    base = cfg["base"].rstrip("/")
    u = urlsplit(base)
    if not public_url(base) or (
        u.scheme != "https" and cfg.get("allowPlainHttp") is not True
    ):
        raise ValueError("HTTPS required unless explicitly opted out")
    options = {}
    if cfg.get("tlsName"):
        if u.scheme != "https":
            raise ValueError("TLS hostname requires HTTPS")
        options = {
            "server_hostname": cfg["tlsName"],
            "assert_hostname": cfg["tlsName"],
            "cert_reqs": "CERT_REQUIRED",
        }
        headers = dict(headers, Host=cfg["tlsName"])
    with urllib3.PoolManager(**options) as pool:
        response = pool.request(
            "GET",
            base + path,
            headers=headers,
            timeout=urllib3.Timeout(connect=3, read=3 if image else 8),
            retries=False,
            redirect=False,
            preload_content=False,
        )
        try:
            if response.status != 200:
                raise ValueError("Provider not ready")
            limit = 98304 if image else 32 * 1024 * 1024
            if image and response.headers.get("Content-Type", "").split(";")[0] not in (
                "image/jpeg", "image/png", "image/webp"
            ):
                raise ValueError("Unexpected artwork type")
            raw = response.read(limit + 1, decode_content=False) if image else response.read(limit + 1)
            if len(raw) > limit:
                raise ValueError("Provider response too large")
            return raw if image else json.loads(raw)
        finally:
            response.close()


def provider(name, cfg, secret):
    if name == "portainer":
        endpoint = int(cfg["endpoint"])
        data = request(
            cfg,
            f"/api/endpoints/{endpoint}/docker/containers/json?all=1",
            {"X-API-Key": secret},
        )
        return from_portainer(data, cfg.get("overrides", {})), {}
    if name == "proxy":
        data = request(
            cfg, "/api/nginx/proxy-hosts", {"Authorization": "Bearer " + secret}
        )
        return from_proxy(data, cfg["suffix"], cfg.get("overrides", {})), {}
    if name == "ha":
        headers = {"Authorization": "Bearer " + secret}
        stats = count_home(request(cfg, "/api/states", headers))
        stats["version"] = request(cfg, "/api/config", headers)["version"]
        return [], stats
    if name == "unifi":
        headers = {"X-API-KEY": secret}
        sites = request(cfg, "/sites", headers)["data"]
        site = cfg.get("site") or (sites[0]["id"] if len(sites) == 1 else "")
        if not re.fullmatch(r"[a-z0-9-]{1,64}", site):
            raise ValueError("Select a UniFi site")
        return [], {
            k: request(cfg, f"/sites/{site}/{k}?limit=1", headers)["totalCount"]
            for k in ("clients", "devices")
        }
    if name == "plex":
        data = request(
            cfg,
            "/status/sessions",
            {"Accept": "application/json", "X-Plex-Token": secret},
        )
        if cfg.get("playback") is True:
            from plex_playback import project, thumbnail

            def artwork(path):
                headers = {"Accept": "image/jpeg,image/png,image/webp", "X-Plex-Token": secret}
                return thumbnail(request(cfg, path, headers, image=True))

            fetch = artwork if cfg.get("posters") is True else None
            return [], project(data["MediaContainer"], secret, fetch)
        return [], {"streams": data["MediaContainer"]["size"]}
    raise ValueError("Unknown provider")


def check_urls(apps, targets):
    """Only check explicit operator-approved, credential-free URLs, never arbitrary imported links."""
    import urllib3

    def check(url):
        try:
            with urllib3.PoolManager() as pool:
                response = pool.request(
                    "GET",
                    url,
                    timeout=urllib3.Timeout(connect=2, read=4),
                    redirect=False,
                    preload_content=False,
                    retries=False,
                )
                try:
                    return health(response.status)
                finally:
                    response.close()
        except (urllib3.exceptions.HTTPError, OSError):
            return "down"

    urls = sorted(
        set(targets).intersection(
            a["url"] for a in apps if a and public_url(a.get("url"))
        )
    )
    if len(urls) > 64:
        raise ValueError("Too many HTTP checks")
    with concurrent.futures.ThreadPoolExecutor(5) as pool:
        statuses = dict(zip(urls, pool.map(check, urls)))
    for a in apps:
        if a and a.get("url") in statuses:
            a["status"] = statuses[a["url"]]


def collect(config, secrets):
    apps = [
        entry("Manual", x["name"], x["url"], x.get("category", "Other"))
        for x in config.get("links", [])
    ]
    metrics, disks = {}, []
    for name, cfg in config.get("providers", {}).items():
        links, values = provider(name, cfg, secrets[cfg["env"]])
        apps.extend(links)
        metrics.update(values)
    for row in config.get("volumes", []):
        disk = os.statvfs(row["path"])
        disks.append(
            {
                "name": row["name"],
                **({"id": row["id"]} if "id" in row else {}),
                "free": disk.f_frsize * disk.f_bavail,
                "total": disk.f_frsize * disk.f_blocks,
            }
        )
    check_urls(apps, config.get("check", []))
    data = snapshot(apps, metrics, disks)
    if "playback" in metrics:
        from plex_playback import attach

        return attach(data, metrics)
    return data


def publish(directory, data):
    encoded = json.dumps(data, ensure_ascii=False).encode()
    if len(encoded) > 524288:
        raise ValueError("Feed too large")
    with tempfile.NamedTemporaryFile(dir=directory, delete=False) as f:
        try:
            f.write(encoded)
            f.flush()
            os.fsync(f.fileno())
            os.replace(f.name, Path(directory) / "discovery.json")
        finally:
            Path(f.name).unlink(missing_ok=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("config", type=Path)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    try:
        publish(
            args.directory, collect(json.loads(args.config.read_text()), os.environ)
        )
    except Exception as error:  # noqa: BLE001 - never emit private provider details from the CLI
        raise SystemExit("Snapshot not replaced: " + type(error).__name__) from None
