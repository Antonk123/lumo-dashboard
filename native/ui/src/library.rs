use crate::{Markup, glyphs, html};
pub use glyphs::BRANDS;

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

pub fn guess(text: &str) -> String {
    fn clean(x: &str) -> String {
        x.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    }
    let raw = clean(text);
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
    BRANDS
        .iter()
        .find(|(id, title)| &id[6..] == name || clean(title) == name)
        .or_else(|| BRANDS.iter().find(|(id, _)| name.starts_with(&id[6..])))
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
    let i = ICONS
        .iter()
        .position(|(id, _)| *id == key)
        .unwrap_or_default();
    html! {span class=(format!("symbol color-{}",i%8)){(icon(ICONS[i].1))}}
}
