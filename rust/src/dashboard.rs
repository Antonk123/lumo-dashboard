// Layout 3 for a standard account. No compatibility writes to Lumo's live schema.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use url::Url;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Dashboard {
    apps: Vec<App>,
    favorites: Vec<String>,
    #[serde(default)]
    widgets: Vec<String>,
    theme: String,
    cards: Vec<Card>,
    groups: Vec<Group>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct App {
    id: String,
    name: String,
    url: String,
    category: String,
    description: String,
    icon: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Group {
    id: String,
    name: String,
    items: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Card {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    size: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    threshold: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    drives: Option<Vec<Drive>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Drive {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

fn text(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= max
}

fn id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn valid_url(s: &str) -> bool {
    if s.chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return false;
    }
    let Some((_, rest)) = s.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !authority.is_empty()
        && !authority.contains('@')
        && Url::parse(s).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
}

impl Dashboard {
    pub fn normalize(&mut self) -> bool {
        if !matches!(self.theme.as_str(), "light" | "dark" | "system")
            || self.groups.len() > 32
            || self.cards.len() > 32
            || self.favorites.len() > 8
        {
            return false;
        }
        let mut apps = HashSet::new();
        for app in &self.apps {
            if !slug(&app.id)
                || !apps.insert(&app.id)
                || !slug(&app.icon)
                || app.icon.len() > 40
                || !text(&app.name, 48)
                || !text(&app.category, 36)
                || app.description.chars().count() > 100
                || !valid_url(&app.url)
            {
                return false;
            }
        }
        let mut favorites = HashSet::new();
        if self
            .favorites
            .iter()
            .any(|key| !apps.contains(key) || !favorites.insert(key))
        {
            return false;
        }
        let mut groups = HashSet::new();
        for group in &self.groups {
            if !id(&group.id)
                || !groups.insert(&group.id)
                || !text(&group.name, 36)
                || group.items.is_empty()
                || group.items.iter().any(|key| !apps.remove(key))
            {
                return false;
            }
        }
        let mut cards = HashSet::new();
        self.widgets.clear();
        for c in &self.cards {
            if !id(&c.id)
                || !cards.insert(&c.id)
                || !matches!(c.size.as_str(), "small" | "medium" | "large")
                || !matches!(
                    c.kind.as_str(),
                    "apps" | "favorites" | "storage" | "clock" | "system"
                )
                || c.name.as_ref().is_some_and(|s| !text(s, 32))
                || c.threshold
                    .is_some_and(|n| c.kind != "storage" || !matches!(n, 5 | 10 | 15 | 20))
                || c.drives.as_ref().is_some_and(|d| {
                    c.kind != "storage"
                        || d.len() != 1
                        || d[0].id != "local"
                        || d[0].label.as_ref().is_some_and(|s| !text(s, 24))
                })
            {
                return false;
            }
            if !self.widgets.contains(&c.kind) {
                self.widgets.push(c.kind.clone());
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn derive_widget_order_from_cards() {
        let mut board: Dashboard = serde_json::from_str(crate::EMPTY).unwrap();
        board.widgets.clear();
        board.cards.swap(0, 1);
        assert!(board.normalize());
        assert_eq!(board.widgets, ["favorites", "apps", "system"]);
    }

    #[test]
    fn only_local_storage_is_available() {
        for (drive, allowed) in [("local", true), ("remote", false)] {
            let mut board: Dashboard = serde_json::from_value(json!({
                "apps":[], "favorites":[], "theme":"dark", "groups":[],
                "cards":[{"id":"disk","type":"storage","size":"small","drives":[{"id":drive}]}]
            }))
            .unwrap();
            assert_eq!(board.normalize(), allowed);
        }
    }

    #[test]
    fn one_group_per_app() {
        let mut board: Dashboard = serde_json::from_value(json!({
            "apps":[{"id":"a","category":"Home","icon":"globe","description":"",
                "name":"Photos","url":"https://photos.example.test/"}],
            "favorites":["a"], "theme":"light", "cards":[],
            "groups":[{"id":"g1","name":"First","items":["a"]},
                      {"id":"g2","name":"Second","items":["a"]}]
        }))
        .unwrap();
        assert!(!board.normalize());
        board.groups.pop();
        assert!(board.normalize());
    }
}
