use std::collections::HashSet;
use std::path::{Component, Path};

use openidea_plugin::{Error, host::fs};
use serde::Deserialize;

use crate::{Catalog, Item, checked_name, stack};

const HISTORY: &str = "~/Library/Application Support/ai.l0ng.openidea/recent.json";

#[derive(Deserialize)]
pub struct Entry {
    path: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    missing: bool,
}

pub fn read() -> Result<Vec<Entry>, Error> {
    let text = fs::read_file(HISTORY).map_err(|error| match error {
        Error::Denied(_) => {
            Error::from("请在设置 → 插件 → 工作区项目树中允许读取 OpenIDEA 最近项目记录。")
        }
        _ => Error::from("未能读取本机的 OpenIDEA 最近项目记录。"),
    })?;
    serde_json::from_str(&text).map_err(|_| "OpenIDEA 最近项目记录格式无效。".into())
}

pub fn merge(catalog: &mut Catalog, entries: Vec<Entry>) -> Result<usize, Error> {
    let mut paths: HashSet<_> = catalog
        .nodes
        .iter()
        .filter_map(|node| match &node.item {
            Item::Project { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    let mut imported = 0;
    for entry in entries {
        let path = Path::new(&entry.path);
        if entry.missing
            || !path.is_absolute()
            || path.components().any(|part| part == Component::ParentDir)
        {
            continue;
        }
        let path = path.components().collect::<std::path::PathBuf>();
        let (Some(folder), Some(path)) = (
            path.file_name().and_then(|name| name.to_str()),
            path.to_str(),
        ) else {
            continue;
        };
        if path.chars().any(char::is_control)
            || catalog.excluded_recent.contains(path)
            || !paths.insert(path.to_owned())
        {
            continue;
        }
        let name = checked_name(&entry.name).unwrap_or_else(|_| folder.into());
        let stack = stack::detect(path).map(str::to_owned);
        catalog.add(
            None,
            name,
            Item::Project {
                folder: folder.into(),
                path: path.into(),
                stack,
            },
        )?;
        imported += 1;
    }
    catalog.group_root_projects()?;
    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    #[test]
    fn groups_by_full_parent_path_and_keeps_existing_edits_on_reimport() {
        let _mock = MockHost::install().with_capabilities(&[]);
        let mut catalog: Catalog = serde_json::from_str(
            r#"{"lastId":1,"nodes":[{"id":1,"parent":null,"name":"手工分组","kind":"group"}]}"#,
        )
        .unwrap();
        let history = r#"[
            {"path":"/east/一期/web"}, {"path":"/east/一期/admin"},
            {"path":"/west/一期/web"}, {"path":"/west/一期/api"},
            {"path":"/other/alone"}, {"path":"/other/alone/"},
            {"path":"ssh://host/project"}, {"path":"/gone/project","missing":true}
        ]"#;
        let entries = || serde_json::from_str(history).unwrap();
        assert_eq!(merge(&mut catalog, entries()).unwrap(), 5);
        let by_path = |catalog: &Catalog, expected: &str| {
            catalog
                .nodes
                .iter()
                .find_map(|node| match &node.item {
                    Item::Project { path, .. } if path == expected => Some((node.id, node.parent)),
                    _ => None,
                })
                .unwrap()
        };
        let (east, east_parent) = by_path(&catalog, "/east/一期/web");
        let (_, west_parent) = by_path(&catalog, "/west/一期/web");
        assert_ne!(east_parent, west_parent);
        assert_eq!(east_parent, by_path(&catalog, "/east/一期/admin").1);
        assert_eq!(west_parent, by_path(&catalog, "/west/一期/api").1);
        assert_eq!(by_path(&catalog, "/other/alone").1, None);
        catalog.rename(east, "设计前端").unwrap();
        catalog.move_project(east, Some(1), None).unwrap();
        assert_eq!(merge(&mut catalog, entries()).unwrap(), 0);
        let project = catalog.nodes.iter().find(|node| node.id == east).unwrap();
        assert_eq!(project.name, "设计前端");
        assert_eq!(project.parent, Some(1));
        catalog.remove_project(east).unwrap();
        assert_eq!(merge(&mut catalog, entries()).unwrap(), 0);
        assert!(catalog.nodes.iter().all(|node| node.id != east));
    }

    #[test]
    fn first_import_groups_an_existing_ungrouped_project_without_renaming_it() {
        let _mock = MockHost::install().with_capabilities(&[]);
        let mut catalog: Catalog = serde_json::from_str(
            r#"{"lastId":1,"nodes":[{"id":1,"parent":null,"name":"一期台账","kind":"project",
                 "folder":"ledger","path":"/work/一期/ledger","stack":null}]}"#,
        )
        .unwrap();
        let entries = || {
            serde_json::from_str(r#"[{"path":"/work/一期/ledger"},{"path":"/work/一期/backend"}]"#)
                .unwrap()
        };
        assert_eq!(merge(&mut catalog, entries()).unwrap(), 1);
        let group = catalog.nodes[0].id;
        let saved = catalog.nodes.iter().find(|node| node.id == 1).unwrap();
        assert_eq!(saved.parent, Some(group));
        assert_eq!(saved.name, "一期台账");
        catalog.imported_recent = true;
        catalog.move_project(1, None, None).unwrap();
        assert_eq!(merge(&mut catalog, entries()).unwrap(), 0);
        assert_eq!(
            catalog
                .nodes
                .iter()
                .find(|node| node.id == 1)
                .unwrap()
                .parent,
            Some(group)
        );
    }
}
