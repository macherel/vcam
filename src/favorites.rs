// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Favorite background links, in folders.
//!
//! Saved as a JSON list of nodes: a link (`id`, `name`, `url`, `refresh_minutes`) or a folder
//! (`id`, `name`, `items`: more nodes). A list of links alone, the format before folders, is a
//! tree without folders. Links and folders share the same ids.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::live::{LiveBackground, default_name};

/// Deepest folder: a folder in a folder… this many levels down. The only limit, so that the
/// file always reads back (the JSON reader refuses data nested over 128 levels).
pub const MAX_DEPTH: usize = 32;
/// Longest name, in characters.
const MAX_NAME: usize = 80;

/// A link kept to be used again as the background.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Favorite {
    /// Identifies the favorite in the `/api/background/favorites/{id}` routes.
    pub id: u32,
    #[schema(example = "Grenoble Bastille")]
    pub name: String,
    /// The link, placeholders included.
    #[schema(example = "https://example.com/webcam/{YYYY}/{MM}/{DD}/{hh}-{mm}.jpg")]
    pub url: String,
    /// Update interval in minutes, `null` to download once.
    #[schema(minimum = 1, maximum = 1440, example = 10)]
    pub refresh_minutes: Option<u32>,
}

impl Favorite {
    /// Checks the link and the interval.
    pub fn validate(&self) -> Result<(), String> {
        LiveBackground {
            url: self.url.clone(),
            refresh_minutes: self.refresh_minutes.unwrap_or(1),
        }
        .validate()
    }
}

/// A folder of favorites.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FavoriteFolder {
    /// Identifies the folder in the `/api/background/favorites/{id}` routes.
    pub id: u32,
    #[schema(example = "Webcams")]
    pub name: String,
    /// Its links and folders, in order.
    #[schema(no_recursion)]
    pub items: Vec<FavoriteNode>,
}

/// A favorite link, or a folder of them (it has `items`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum FavoriteNode {
    Folder(FavoriteFolder),
    Link(Favorite),
}

impl FavoriteNode {
    pub fn id(&self) -> u32 {
        match self {
            Self::Folder(f) => f.id,
            Self::Link(f) => f.id,
        }
    }
}

/// Where a node goes in [`Favorites::arrange`]: its id and, for a folder, its items.
#[derive(Clone, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Arrangement {
    pub id: u32,
    /// A folder's links and folders, in order; leave it out for a link.
    #[schema(no_recursion)]
    pub items: Option<Vec<Arrangement>>,
}

/// The favorites: links and folders, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Favorites(pub Vec<FavoriteNode>);

fn clean_name(name: &str) -> String {
    name.trim().chars().take(MAX_NAME).collect()
}

/// Visits every node, with its depth (0 at the top).
fn walk<'a>(nodes: &'a [FavoriteNode], depth: usize, f: &mut impl FnMut(&'a FavoriteNode, usize)) {
    for n in nodes {
        f(n, depth);
        if let FavoriteNode::Folder(folder) = n {
            walk(&folder.items, depth + 1, f);
        }
    }
}

impl Favorites {
    fn next_id(&self) -> u32 {
        let mut max = 0;
        walk(&self.0, 0, &mut |n, _| max = max.max(n.id()));
        max + 1
    }

    /// The items of the folder `id` (`None`: the top level), and the folder's depth.
    fn items_mut(
        &mut self,
        folder: Option<u32>,
    ) -> Result<(&mut Vec<FavoriteNode>, usize), String> {
        fn find(
            nodes: &mut [FavoriteNode],
            id: u32,
            depth: usize,
        ) -> Option<(&mut Vec<FavoriteNode>, usize)> {
            for n in nodes.iter_mut() {
                if let FavoriteNode::Folder(f) = n {
                    if f.id == id {
                        return Some((&mut f.items, depth + 1));
                    }
                    if let Some(found) = find(&mut f.items, id, depth + 1) {
                        return Some(found);
                    }
                }
            }
            None
        }
        match folder {
            None => Ok((&mut self.0, 0)),
            Some(id) => find(&mut self.0, id, 0).ok_or_else(|| "no such folder".to_string()),
        }
    }

    fn node_mut(&mut self, id: u32) -> Option<&mut FavoriteNode> {
        fn find(nodes: &mut [FavoriteNode], id: u32) -> Option<&mut FavoriteNode> {
            for n in nodes.iter_mut() {
                if n.id() == id {
                    return Some(n);
                }
                if let FavoriteNode::Folder(f) = n
                    && let Some(found) = find(&mut f.items, id)
                {
                    return Some(found);
                }
            }
            None
        }
        find(&mut self.0, id)
    }

    /// Adds a link at the end of `folder` (`None`: the top level), or renames the one with the
    /// same link and interval, wherever it is.
    pub fn add_link(
        &mut self,
        name: &str,
        url: &str,
        refresh_minutes: Option<u32>,
        folder: Option<u32>,
    ) -> Result<(), String> {
        let url = url.trim();
        let mut name = clean_name(name);
        if name.is_empty() {
            name = default_name(url);
        }
        let fav = Favorite {
            id: self.next_id(),
            name,
            url: url.to_string(),
            refresh_minutes,
        };
        fav.validate()?;
        let mut same = None;
        walk(&self.0, 0, &mut |n, _| {
            if let FavoriteNode::Link(f) = n
                && f.url == fav.url
                && f.refresh_minutes == fav.refresh_minutes
            {
                same = Some(f.id);
            }
        });
        if let Some(id) = same {
            if let Some(FavoriteNode::Link(f)) = self.node_mut(id) {
                f.name = fav.name;
            }
            return Ok(());
        }
        self.items_mut(folder)?.0.push(FavoriteNode::Link(fav));
        Ok(())
    }

    /// Adds an empty folder at the end of `parent` (`None`: the top level); returns its id.
    pub fn add_folder(&mut self, name: &str, parent: Option<u32>) -> Result<u32, String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("a folder needs a name".into());
        }
        let id = self.next_id();
        let (items, depth) = self.items_mut(parent)?;
        if depth >= MAX_DEPTH {
            return Err(format!(
                "folders can't go more than {MAX_DEPTH} levels deep"
            ));
        }
        items.push(FavoriteNode::Folder(FavoriteFolder {
            id,
            name,
            items: Vec::new(),
        }));
        Ok(id)
    }

    /// Renames a link or a folder.
    pub fn rename(&mut self, id: u32, name: &str) -> Result<(), String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("the name can't be empty".into());
        }
        match self.node_mut(id).ok_or("no such favorite or folder")? {
            FavoriteNode::Folder(f) => f.name = name,
            FavoriteNode::Link(f) => f.name = name,
        }
        Ok(())
    }

    /// Removes a link, or a folder with all it contains. Whether it was there.
    pub fn remove(&mut self, id: u32) -> bool {
        fn remove(nodes: &mut Vec<FavoriteNode>, id: u32) -> bool {
            if let Some(i) = nodes.iter().position(|n| n.id() == id) {
                nodes.remove(i);
                return true;
            }
            nodes.iter_mut().any(|n| match n {
                FavoriteNode::Folder(f) => remove(&mut f.items, id),
                FavoriteNode::Link(_) => false,
            })
        }
        remove(&mut self.0, id)
    }

    /// Puts the links and folders where `layout` says: it must list each of them once, folders
    /// with their `items` and links without.
    pub fn arrange(&mut self, layout: &[Arrangement]) -> Result<(), String> {
        const CHANGED: &str = "the new arrangement must list each favorite and folder once (the \
                               favorites may have changed: reload them)";
        // Every node, folders emptied.
        let mut nodes: HashMap<u32, FavoriteNode> = HashMap::new();
        fn take(list: Vec<FavoriteNode>, nodes: &mut HashMap<u32, FavoriteNode>) {
            for n in list {
                match n {
                    FavoriteNode::Folder(mut f) => {
                        take(std::mem::take(&mut f.items), nodes);
                        nodes.insert(f.id, FavoriteNode::Folder(f));
                    }
                    link => {
                        nodes.insert(link.id(), link);
                    }
                }
            }
        }
        fn build(
            layout: &[Arrangement],
            nodes: &mut HashMap<u32, FavoriteNode>,
            depth: usize,
        ) -> Result<Vec<FavoriteNode>, String> {
            layout
                .iter()
                .map(|a| match (nodes.remove(&a.id), &a.items) {
                    (Some(FavoriteNode::Link(f)), None) => Ok(FavoriteNode::Link(f)),
                    (Some(FavoriteNode::Folder(mut f)), Some(items)) => {
                        if depth >= MAX_DEPTH {
                            return Err(format!(
                                "folders can't go more than {MAX_DEPTH} levels deep"
                            ));
                        }
                        f.items = build(items, nodes, depth + 1)?;
                        Ok(FavoriteNode::Folder(f))
                    }
                    _ => Err(CHANGED.to_string()),
                })
                .collect()
        }
        take(self.0.clone(), &mut nodes);
        let arranged = build(layout, &mut nodes, 0)?;
        if !nodes.is_empty() {
            return Err(CHANGED.into());
        }
        self.0 = arranged;
        Ok(())
    }

    /// Drops what can't be used (e.g. hand-edited): invalid links, folders without a name or too
    /// deep, ids seen already; and links or folders past the limits.
    pub fn cleaned(self) -> Self {
        fn clean(
            nodes: Vec<FavoriteNode>,
            depth: usize,
            seen: &mut HashSet<u32>,
        ) -> Vec<FavoriteNode> {
            let mut out = Vec::new();
            for n in nodes {
                let id = n.id();
                if seen.contains(&id) {
                    log::warn!("ignoring a favorite or folder with the same id as another ({id})");
                    continue;
                }
                match n {
                    FavoriteNode::Link(f) => {
                        if let Err(e) = f.validate() {
                            log::warn!("ignoring the favorite {:?}: {e}", f.name);
                        } else {
                            seen.insert(id);
                            out.push(FavoriteNode::Link(f));
                        }
                    }
                    FavoriteNode::Folder(mut f) => {
                        f.name = clean_name(&f.name);
                        if f.name.is_empty() || depth >= MAX_DEPTH {
                            log::warn!("ignoring the favorites folder {id} and what it contains");
                        } else {
                            seen.insert(id);
                            f.items = clean(f.items, depth + 1, seen);
                            out.push(FavoriteNode::Folder(f));
                        }
                    }
                }
            }
            out
        }
        Self(clean(self.0, 0, &mut HashSet::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(nodes: &[FavoriteNode]) -> String {
        let parts: Vec<String> = nodes
            .iter()
            .map(|n| match n {
                FavoriteNode::Link(f) => f.id.to_string(),
                FavoriteNode::Folder(f) => format!("{}[{}]", f.id, ids(&f.items)),
            })
            .collect();
        parts.join(" ")
    }

    fn layout(json: &str) -> Vec<Arrangement> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn links_and_folders() {
        let mut favs = Favorites::default();
        favs.add_link("", "https://x/cam/{hh}-{mm}.jpg", Some(10), None)
            .unwrap();
        favs.add_link(" Beach ", "https://x/beach.jpg", None, None)
            .unwrap();
        let webcams = favs.add_folder(" Webcams ", None).unwrap();
        favs.add_link("Alps", "https://x/alps.jpg", Some(5), Some(webcams))
            .unwrap();
        let sub = favs.add_folder("Old", Some(webcams)).unwrap();
        assert_eq!(ids(&favs.0), "1 2 3[4 5[]]");
        // The same link and interval again: renamed where it is.
        favs.add_link("Mountains", "https://x/alps.jpg", Some(5), None)
            .unwrap();
        assert_eq!(ids(&favs.0), "1 2 3[4 5[]]");
        favs.rename(sub, "Archive").unwrap();
        let json = serde_json::to_value(&favs).unwrap();
        assert_eq!(json[0]["name"], "cam");
        assert_eq!(json[2]["name"], "Webcams");
        assert_eq!(json[2]["items"][0]["name"], "Mountains");
        assert_eq!(json[2]["items"][1]["name"], "Archive");
        // Round trip.
        let back: Favorites = serde_json::from_value(json).unwrap();
        assert_eq!(back, favs);

        assert!(favs.add_folder(" ", None).is_err());
        assert!(
            favs.add_link("", "https://x/a.jpg", None, Some(99))
                .is_err()
        );
        assert!(
            favs.add_link("", "https://x/a.jpg", None, Some(1)).is_err(),
            "1 is a link"
        );
        assert!(favs.rename(99, "x").is_err());

        // A folder is removed with what it contains.
        assert!(favs.remove(webcams));
        assert_eq!(ids(&favs.0), "1 2");
        assert!(!favs.remove(webcams));
    }

    #[test]
    fn another_interval_is_another_favorite() {
        let mut favs = Favorites::default();
        favs.add_link("", "https://x/cam/{hh}-{mm}.jpg", Some(10), None)
            .unwrap();
        favs.add_link("", "https://x/cam/{hh}-{mm}.jpg", Some(5), None)
            .unwrap();
        assert_eq!(ids(&favs.0), "1 2");
        assert!(favs.add_link("", "https://x/{HH}.jpg", None, None).is_err());
        assert!(favs.add_link("", "https://x/a.jpg", Some(0), None).is_err());
        assert_eq!(ids(&favs.0), "1 2");
    }

    #[test]
    fn arranging() {
        let mut favs = Favorites::default();
        for url in ["https://x/a.jpg", "https://x/b.jpg", "https://x/c.jpg"] {
            favs.add_link("", url, None, None).unwrap();
        }
        let f = favs.add_folder("F", None).unwrap();
        assert_eq!(f, 4);
        favs.arrange(&layout(
            r#"[{"id":4,"items":[{"id":3},{"id":1}]},{"id":2}]"#,
        ))
        .unwrap();
        assert_eq!(ids(&favs.0), "4[3 1] 2");
        let before = favs.clone();
        for bad in [
            r#"[{"id":4,"items":[{"id":3}]},{"id":2}]"#, // 1 missing
            r#"[{"id":4,"items":[{"id":3},{"id":1}]},{"id":2},{"id":2}]"#, // 2 twice
            r#"[{"id":4},{"id":3},{"id":1},{"id":2}]"#,  // folder without items
            r#"[{"id":4,"items":[]},{"id":3,"items":[]},{"id":1},{"id":2}]"#, // link with items
            r#"[{"id":4,"items":[{"id":3},{"id":1},{"id":9}]},{"id":2}]"#, // unknown id
        ] {
            assert!(favs.arrange(&layout(bad)).is_err(), "{bad}");
            assert_eq!(favs, before);
        }
    }

    #[test]
    fn too_deep() {
        let mut favs = Favorites::default();
        let mut parent = None;
        for i in 0..MAX_DEPTH {
            parent = Some(favs.add_folder(&format!("F{i}"), parent).unwrap());
        }
        assert!(favs.add_folder("deeper", parent).is_err());
        favs.add_link("", "https://x/a.jpg", None, parent).unwrap();
    }

    #[test]
    fn the_old_flat_list_still_loads() {
        let old = r#"[{"id":1,"name":"a","url":"ftp://x","refresh_minutes":null},
                      {"id":2,"name":"b","url":"https://x/b.jpg","refresh_minutes":10},
                      {"id":3,"name":"c","url":"https://x/c.jpg","refresh_minutes":null},
                      {"id":3,"name":"dup","url":"https://x/d.jpg","refresh_minutes":null},
                      {"id":4,"name":" ","items":[]}]"#;
        let favs: Favorites = serde_json::from_str(old).unwrap();
        let favs = favs.cleaned();
        assert_eq!(ids(&favs.0), "2 3");
    }
}
