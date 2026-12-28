import json
import unittest

from collector import (
    count_home,
    from_portainer,
    from_proxy,
    health,
    public_url,
    snapshot,
)


class CollectorTests(unittest.TestCase):
    def test_selectable_volumes_are_not_limited_to_three(self):
        rows = [dict(id=f"vol-{i}", name=f"Media {i}", free=0, total=100) for i in range(6)]
        self.assertEqual(snapshot([], {}, rows)["disks"], rows)

    def test_metadata_only_and_explicit_targets(self):
        rows = [
            {
                "Names": ["/photos"],
                "State": "running",
                "Labels": {
                    "homepage.href": "https://photos.example.test/",
                    "secret": "never",
                },
                "Env": ["never"],
            },
            {"Names": ["/other"], "Labels": {"homepage.href": "file:///not-an-app"}},
            {"Names": ["/agent"], "Ports": [{"PublicPort": 1234}]},
        ]
        items = from_portainer(rows, {})
        self.assertEqual(len(items), 1)
        self.assertEqual(items[0]["status"], "running")
        self.assertNotIn("never", json.dumps(items))
        self.assertEqual(
            from_portainer(
                rows,
                {"photos": {"name": "Custom", "url": "https://local.example.test/"}},
            )[0]["name"],
            "Custom",
        )

    def test_no_sensitive_links(self):
        for url in [
            "https://u:p@box/",
            "https://a/?key=q",
            "https://host/#x",
            "ftp://test",
            "javascript:void(0)",
            "https://example.test/a b",
            r"http://example.test\@other/",
            "http://host:99999",
        ]:
            self.assertFalse(public_url(url), url)
        self.assertTrue(public_url("https://files.example.test:8080/photos"))

    def test_proxy_host_rules_and_dedup_at_source(self):
        rows = [
            {
                "domain_names": [
                    "photos.example.test",
                    "*.example.test",
                    "photos.example.test",
                    "bad.example",
                    "other.example.test",
                ],
                "certificate_id": 1,
                "advanced_config": "never",
                "enabled": 1,
            },
            {"domain_names": ["off.example.test"], "enabled": 0},
        ]
        entries = from_proxy(rows, "example.test", {"other.example.test": None})
        self.assertEqual([x["url"] for x in entries], ["https://photos.example.test/"])
        self.assertNotIn("never", json.dumps(entries))

    def test_widget_allowlist_and_states(self):
        metrics = count_home(
            [
                {
                    "entity_id": "light.a",
                    "state": "on",
                    "attributes": {"name": "never"},
                },
                {"entity_id": "light.b", "state": "unavailable"},
                {"entity_id": "switch.a", "state": "on"},
            ]
        )
        self.assertEqual(metrics, {"lights": 1, "entities": 3})
        result = snapshot(
            [],
            dict(metrics, streams=0, label="never", devices=-1),
            [{"name": "Apps", "total": 123, "free": 0, "path": "never"}],
        )
        self.assertNotIn("never", json.dumps(result))
        self.assertNotIn("devices", result["metrics"])
        self.assertEqual(result["metrics"]["streams"], 0)
        self.assertEqual(
            [health(c) for c in (200, 302, 401, 403, 404, 502)],
            ["up", "up", "protected", "protected", "down", "down"],
        )


if __name__ == "__main__":
    unittest.main()
