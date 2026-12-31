use std::{collections::HashSet, env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=logos");
    let mut keys = HashSet::new();
    let mut rows = String::from("&[\n");
    for dir in [Path::new("logos"), Path::new("logos/local")] {
        if !dir.exists() {
            continue;
        }
        let catalog = fs::read_to_string(dir.join("catalog.txt")).expect("Missing logo catalog");
        for line in catalog.lines().filter(|line| !line.trim().is_empty()) {
            let [slug, title, fallback] = line
                .split('|')
                .collect::<Vec<_>>()
                .try_into()
                .expect("Expected slug|title|fallback");
            assert!(
                (1..=34).contains(&slug.len())
                    && slug
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            );
            assert!(
                keys.insert(slug.to_owned()) && !title.is_empty(),
                "Invalid logo {slug}"
            );
            assert!(
                dir.join(format!("{slug}.svg")).is_file(),
                "Missing logo {slug}"
            );
            rows.push_str(&format!("(\"brand-{slug}\", {title:?}, {fallback:?}),\n"));
        }
    }
    rows.push(']');
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("logos.rs"),
        rows,
    )
    .unwrap();
}
