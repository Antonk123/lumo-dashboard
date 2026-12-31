use crate::{Markup, glyphs, html};
// Only trusted, bundled files can be selected as images.
const LOGOS: &[(&str, &str, &str)] = &[
    ("brand-filebrowser", "Filebrowser", "globe"),
    ("brand-whatsupdocker", "What's Up Docker", "globe"),
    ("brand-prowlarr", "Prowlarr", "globe"),
    ("brand-openspeedtest", "OpenSpeedTest", "network"),
    ("brand-scrypted", "Scrypted", "globe"),
    ("brand-seerr", "Seerr", "globe"),
    ("brand-tautulli", "Tautulli", "film"),
    ("brand-deckarr", "Deckarr", "globe"),
    ("brand-fastic", "Fastic", "graph"),
    ("brand-homeboard", "Homeboard", "globe"),
];

pub fn brands() -> impl Iterator<Item = (&'static str, &'static str)> {
    glyphs::BRANDS
        .iter()
        .copied()
        .chain(LOGOS.iter().map(|&(id, title, _)| (id, title)))
}

pub fn aliases(key: &str) -> &'static str {
    match key {
        "brand-ubiquiti" => "UniFi",
        "brand-whatsupdocker" => "WUD Whats Up Docker What Up Docker",
        "brand-openspeedtest" => "Speedtest",
        _ => "",
    }
}

pub const ICONS: &[(&str, &str)] = &[
    ("globe", "Globe"),
    ("home", "House"),
    ("photos", "Image"),
    ("film", "Film"),
    ("server", "Server"),
    ("cloud", "Cloud"),
    ("files", "Folder"),
    ("network", "Wifi"),
    ("music", "Music"),
    ("audio", "Headphones"),
    ("monitor", "Activity"),
    ("media", "Tv"),
    ("graph", "ChartNoAxesCombined"),
    ("storage", "HardDrive"),
    ("box", "Boxes"),
    ("disc", "Disc3"),
];

fn clean(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase()
}

fn logo(raw: &str) -> Option<(&'static str, &'static str)> {
    let name = match raw {
        "wud" | "whatupdocker" => "whatsupdocker",
        "speedtest" => "openspeedtest",
        other => other,
    };
    LOGOS
        .iter()
        .find(|(id, _, _)| &id[6..] == name)
        .map(|&(key, _, fallback)| (key, fallback))
}

// Older dashboards don't distinguish a default symbol from a deliberate choice.
// Scope upgrades to known placeholders. Explicit symbol selections opt out.
pub fn app_icon(app: &crate::Value) -> &str {
    let saved = crate::s(&app["icon"]);
    if let Some(key) = saved.strip_prefix("manual-") {
        return key;
    }
    if !saved.starts_with("brand-")
        && let Some((key, fallback)) = logo(&clean(crate::s(&app["name"])))
        && (saved == "globe" || saved == fallback)
    {
        return key;
    }
    saved
}

pub fn save_icon(name: &str, icon: &str) -> String {
    if let Some((_, fallback)) = logo(&clean(name))
        && (icon == "globe" || icon == fallback)
    {
        return format!("manual-{icon}");
    }
    icon.to_owned()
}

pub fn guess(text: &str) -> String {
    let raw = clean(text);
    if let Some((id, _)) = logo(&raw) {
        return id.into();
    }
    let name = match raw.as_str() {
        "unifi" | "unifinetwork" => "ubiquiti",
        "npm" => "nginxproxymanager",
        "ha" => "homeassistant",
        "pbs" | "pve" => "proxmox",
        "uptime" => "uptimekuma",
        "qbit" => "qbittorrent",
        "plexmediaserver" => "plex",
        "photos" => "immich",
        other => other,
    };
    glyphs::BRANDS
        .iter()
        .find(|(id, title)| &id[6..] == name || clean(title) == name)
        .or_else(|| {
            glyphs::BRANDS
                .iter()
                .find(|(id, _)| name.starts_with(&id[6..]))
        })
        .map_or_else(String::new, |(id, _)| id.to_string())
}

pub fn icon(key: &str) -> Markup {
    maud::PreEscaped(glyphs::glyph(key).trim_end().to_owned())
}
pub fn symbol(key: &str) -> Markup {
    if let Some((bg, fg, path)) = glyphs::brand(key) {
        return html! {span data-brand=(&key[6..]) class="symbol branded" style=(format!("background-color:{bg};color:{fg}")){
            svg aria-hidden="true" viewBox="0 0 24 24" {path fill="currentColor" d=(path){}}
        }};
    }
    if LOGOS.iter().any(|(id, _, _)| *id == key) {
        let slug = &key[6..];
        return html! {
            span class="symbol branded app-logo" data-brand=(slug) {
                img src=(format!("/logo-{slug}.svg")) alt="";
            }
        };
    }
    let i = ICONS
        .iter()
        .position(|(id, _)| *id == key)
        .unwrap_or_default();
    html! {span class=(format!("symbol color-{}",i%8)){(icon(ICONS[i].1))}}
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_and_old_symbols_resolve_to_the_same_logo() {
        let mut ids = std::collections::HashSet::new();
        assert!(brands().all(|(id, _)| ids.insert(id)));
        for &(key, title, fallback) in LOGOS {
            assert!(ICONS.iter().any(|&(id, _)| id == fallback));
            assert_eq!(guess(title), key);
            for icon in ["globe", fallback] {
                let app = json!({"name": title, "icon": icon});
                assert_eq!(app_icon(&app), key);
                assert_eq!(
                    app_icon(&json!({"name":title,"icon":save_icon(title,icon)})),
                    icon
                );
            }
            for icon in ["brand-plex", "music"] {
                assert_eq!(app_icon(&json!({"name":title,"icon":icon})), icon);
            }
        }
    }

    #[test]
    fn aliases_are_exact_after_normalization() {
        for name in [
            " WUD ",
            "what up docker",
            "What’s Up Docker",
            "whats-up-docker",
        ] {
            assert_eq!(guess(name), "brand-whatsupdocker");
        }
        assert_eq!(guess("Speedtest"), "brand-openspeedtest");
        assert_eq!(guess("File Browser"), "brand-filebrowser");
        assert_eq!(guess("Prowlarr"), "brand-prowlarr");
        assert_eq!(guess("UniFi"), "brand-ubiquiti");
        assert_eq!(guess("Sonarr"), "brand-sonarr");
        assert!(guess("Speedtest Tracker").is_empty());
        assert_eq!(app_icon(&json!({"name":"Other","icon":"film"})), "film");
    }
}
