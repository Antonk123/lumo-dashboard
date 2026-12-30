import json
import base64
import io
import importlib.util
import unittest
from unittest.mock import patch

import collector
import plex_playback as plex

from collector import (
    count_home,
    from_portainer,
    from_proxy,
    health,
    public_url,
    snapshot,
)


class CollectorTests(unittest.TestCase):
    def test_artwork_yields_to_the_snapshot_budget(self):
        base = dict(metrics=dict(streams=7, plays=19), padding="x" * 524000)
        sample = dict(streams=1, playback=[dict(title="Film", poster="x" * 400)])
        enriched = plex.attach(base, sample)
        self.assertEqual(enriched["metrics"], dict(streams=1, plays=19))
        self.assertEqual(enriched["playback"], [dict(title="Film")])
        self.assertEqual(base["metrics"]["streams"], 7)
        self.assertNotIn("playback", base)
        self.assertNotIn("playback", plex.attach(dict(base, padding="x" * 524220), sample))

    def test_artwork_is_bound_to_the_show_not_the_episode_still(self):
        row = dict(type="episode", title="Pilot", Player=dict(title="TV", state="playing"),
                   User=dict(title="Demo"), grandparentThumb="/library/metadata/51/thumb/8",
                   parentRatingKey="27", ratingKey="99", thumb="/library/metadata/99/thumb")
        calls = []
        def image(path):
            calls.append(path)
            raise TimeoutError()

        for expected in ("51", "27", None, "99"):
            calls.clear()
            sample = plex.project(dict(size=2, Metadata=[row, row]), "fixture-key", image)
            self.assertEqual(len(sample["playback"]), 2)
            self.assertNotIn("poster", sample["playback"][0])
            self.assertEqual(len(calls), int(bool(expected)))
            if expected:
                self.assertEqual(calls, [plex.poster_path(expected)])
            if expected == "51":
                row.update(grandparentThumb="https://example.test/", grandparentRatingKey=[12])
            elif expected == "27":
                row.update(parentRatingKey="../../other")
            else:
                row.update(type="movie")

    def test_unavailable_is_not_idle_and_labels_are_bounded(self):
        secret = "fixture-key"
        self.assertEqual(plex.project({"size": 0}, secret), {"streams": 0, "playback": []})
        self.assertEqual(plex.project({"size": 1}, secret), {"streams": 1})
        row = dict(title="Movie", User=dict(title="A" * 63 + "🎬"),
                   Player=dict(title="Tablet", state="playing"), duration=1, viewOffset=2)
        rows = [dict(row, title="X" * 198 + secret), dict(row, title="https://example.test/"),
                dict(row, User=dict(title="X" * 62 + secret)), dict(row, Player={}), row]
        data = plex.project(dict(size=len(rows), Metadata=rows), " " + secret + " ")
        self.assertEqual(data["playback"], [dict(viewer="A" * 63, title="Movie", player="Tablet", state="playing")])
        many = plex.project(dict(size=13, Metadata=[row] * 13), secret)
        self.assertEqual((many["streams"], len(many["playback"])), (13, 12))

    @unittest.skipUnless(importlib.util.find_spec("PIL"), "optional Pillow dependency")
    def test_python_collector_reencodes_artwork(self):
        from PIL import Image

        image = io.BytesIO()
        Image.new("RGB", (300, 450), "red").save(image, "JPEG", comment=b"private")
        cfg = dict(env="MEDIA", base="https://media.example.test", playback=True, posters=True)
        row = dict(title="Movie", type="movie", ratingKey="21", User=dict(title="Demo"),
                   Player=dict(title="Tablet", state="playing"))
        sample = dict(MediaContainer=dict(size=1, Metadata=[row]))
        with patch.object(collector, "request", side_effect=[sample, image.getvalue()]) as get:
            feed = collector.collect({"providers": {"plex": cfg}}, {"MEDIA": "fixture-key"})
            self.assertEqual(get.call_args.args[1], plex.poster_path("21"))
        uri = feed["playback"][0]["poster"]
        self.assertTrue(uri.startswith("data:image/webp;base64,"))
        raw = base64.b64decode(uri.split(",")[1], validate=True)
        self.assertLessEqual(len(raw), 12288)
        self.assertEqual(raw[12:16], b"VP8 ")
        self.assertNotIn(b"private", raw)
        with Image.open(io.BytesIO(raw)) as result:
            result.load()
            self.assertLessEqual(result.width, 320)
            self.assertLessEqual(result.height, 480)

    def test_plex_details_require_explicit_consent(self):
        cfg = {"env": "MEDIA", "base": "https://media.example.test"}
        episode = dict(type="episode", grandparentTitle="Example", parentIndex=0,
                       index=3, title="Pilot", Player=dict(title="TV", state="paused"),
                       User=dict(title="Guest"), duration=500, viewOffset=12,
                       Media=[{}, dict(selected=True, videoResolution="1080")],
                       TranscodeSession=dict(videoDecision="copy", audioDecision="transcode"))
        movie = dict(type="movie", title="Film", User=dict(title="Second"),
                     Player=dict(state="buffering", product="Mobile"),
                     Media=[dict(Part=[dict(decision="directplay")])])
        sample = dict(MediaContainer=dict(size=2, Metadata=[episode, movie]))
        with patch.object(collector, "request", return_value=sample) as request:
            for value in (None, False, 1, "true", True):
                cfg["playback"] = value
                feed = collector.collect({"providers": {"plex": cfg}}, {"MEDIA": "fixture-key"})
                self.assertEqual(feed["metrics"], {"streams": 2})
                if value is not True:
                    self.assertNotIn("playback", feed)
            self.assertEqual(request.call_count, 5)
            self.assertEqual(feed.get("playback"), [
                dict(title="Example · S00E03 · Pilot", viewer="Guest", player="TV",
                     positionMs=12, durationMs=500, state="paused", quality="1080p",
                     decision="Transcode"),
                dict(title="Film", viewer="Second", player="Mobile", state="buffering",
                     decision="Direct Play"),
            ])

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
