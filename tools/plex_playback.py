"""Opt-in, current Plex sessions for the administrator discovery feed."""

import base64
import io
import json
import re
import time


def selected(rows):
    if not isinstance(rows, list):
        return {}
    items = [row for row in rows if isinstance(row, dict)]
    return next((r for r in items if r.get("selected") in (1, "1")), items[0] if items else {})


def number(value):
    if type(value) in (str, int) and re.fullmatch(r"[0-9]{1,15}", str(value)):
        return int(value)
    return None


def label(value, limit=64):
    if not isinstance(value, str) or re.search(r"[\x00-\x1f\x7f]|://|(?i:x-plex-token)|[/\\]library/metadata/", value):
        return ""
    return value.strip().encode("utf-16-le", "replace")[:2 * limit].decode("utf-16-le", "ignore").strip()


def session(item):
    player, user = item.get("Player"), item.get("User")
    if not isinstance(player, dict) or not isinstance(user, dict):
        return None
    state = player.get("state")
    viewer = label(user.get("title"))
    device = label(player.get("title")) or label(player.get("product")) or label(player.get("platform"))
    title = label(item.get("title"), 200)
    if item.get("type") == "episode":
        series = label(item.get("grandparentTitle"), 200)
        season, episode = number(item.get("parentIndex")), number(item.get("index"))
        code = f"S{season:02}E{episode:02}" if None not in (season, episode) else ""
        title = label(" · ".join(filter(None, (series, code, title))), 200)
    if not (viewer and device and title and state in ("playing", "paused", "buffering")):
        return None
    row = dict(viewer=viewer, player=device, title=title, state=state)
    position, duration = number(item.get("viewOffset")), number(item.get("duration"))
    if duration and position is not None and position <= duration:
        row.update(positionMs=position, durationMs=duration)

    media = selected(item.get("Media"))
    part = selected(media.get("Part"))
    transcode = item.get("TranscodeSession")
    if not isinstance(transcode, dict):
        transcode = {}
    resolution = str(media.get("videoResolution", "")).lower()
    if re.fullmatch(r"[0-9]{3,4}[ip]?|[248]k|sd|hd", resolution):
        row["quality"] = resolution + "p" if resolution.isdigit() else resolution.upper()
    height = number(transcode.get("height"))
    if height and height <= 16384:
        row["quality"] = f"{height}p"
    decisions = [transcode.get(k) or media.get(k) for k in ("videoDecision", "audioDecision")]
    decisions.append(part.get("decision"))
    for key, name in (("transcode", "Transcode"), ("copy", "Direct Stream"), ("directplay", "Direct Play")):
        if key in decisions:
            row["decision"] = name
            break
    return row


def poster_key(item):
    if item.get("type") == "episode":
        fields = (("grandparentThumb", "grandparentRatingKey"), ("parentThumb", "parentRatingKey"))
    elif item.get("type") == "movie":
        fields = (("thumb", "ratingKey"),)
    else:
        return None
    for thumb, key in fields:
        path = item.get(thumb)
        if isinstance(path, str):
            match = re.fullmatch(r"/library/metadata/([0-9]{1,20})/thumb(?:/[0-9]{1,20})?", path)
            if match:
                return match[1]
        value = item.get(key)
        if type(value) in (str, int) and re.fullmatch(r"[0-9]{1,20}", str(value)):
            return str(value)
    return None


def poster_path(key):
    if not re.fullmatch(r"[0-9]{1,20}", key):
        raise ValueError("Invalid image reference")
    return ("/photo/:/transcode?width=192&height=288&minSize=0&upscale=0"
            f"&url=%2Flibrary%2Fmetadata%2F{key}%2Fthumb")


def thumbnail(raw):
    from PIL import Image

    if len(raw) > 98304:
        raise ValueError("Oversized artwork")
    with Image.open(io.BytesIO(raw), formats=("JPEG", "PNG", "WEBP")) as source:
        if source.width > 640 or source.height > 960 or getattr(source, "is_animated", False):
            raise ValueError("Unexpected artwork")
        image = source.convert("RGB")
    image.info.clear()
    for width in (192, 128, 80):
        image.thumbnail((width, width * 3 // 2))
        output = io.BytesIO()
        image.save(output, format="WEBP", quality=76)
        if output.tell() <= 12288:
            return "data:image/webp;base64," + base64.b64encode(output.getvalue()).decode("ascii")
    raise ValueError("Oversized thumbnail")


def project(container, secret, artwork=None):
    count = container["size"]
    if type(count) is not int or count < 0 or count > 100000:
        raise ValueError("Invalid session count")
    result = {"streams": count}
    items = container.get("Metadata", [])
    if not isinstance(items, list) or len(items) != count:
        return result
    rows, images = [], {}
    deadline = time.monotonic() + 8
    wire = secret.strip()
    for item in items[:12]:
        if not isinstance(item, dict) or not wire:
            continue
        # Reject reflected credentials before truncation, including the wire spelling.
        if json.dumps(wire, ensure_ascii=False)[1:-1] in json.dumps(item, ensure_ascii=False):
            continue
        row = session(item)
        if not row or any(wire in str(v) for v in row.values()):
            continue
        rows.append(row)
        key = poster_key(item)
        if not artwork or not key or wire in key:
            continue
        if key not in images and time.monotonic() < deadline:
            try:
                images[key] = artwork(poster_path(key))
            except Exception:
                images[key] = None  # Do not retry failures for concurrent viewers.
        if images.get(key) and wire not in images[key]:
            row["poster"] = images[key]
    if rows or not count:
        result["playback"] = rows
    return result


def attach(data, sample):
    """Keep the original feed intact; drop artwork first under size pressure."""
    base = dict(data, metrics=dict(data["metrics"], streams=sample["streams"]))
    if "playback" not in sample:
        return base
    rows = sample["playback"]
    for candidate in (rows, [{k: v for k, v in row.items() if k != "poster"} for row in rows]):
        enriched = dict(base, playback=candidate)
        if len(json.dumps(enriched, ensure_ascii=False, allow_nan=False).encode()) <= 524288:
            return enriched
    return base
