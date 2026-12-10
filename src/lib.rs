use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{Error, Invocation, Plugin, host, register_plugin};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod recent;
mod stack;

const VIEW: &str = "project-tree";
const STORAGE_KEY: &str = "project-tree-v1";

#[derive(Default)]
struct ProjectTree;

impl Plugin for ProjectTree {
    fn run_command(
        &mut self,
        id: &str,
        _ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        Err(Error::NotFound(id.into()))
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    last_id: u32,
    nodes: Vec<Node>,
    #[serde(default)]
    imported_recent: bool,
    #[serde(default)]
    excluded_recent: BTreeSet<String>,
    #[serde(default)]
    grouped_existing_root: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    id: u32,
    parent: Option<u32>,
    name: String,
    #[serde(flatten)]
    item: Item,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Item {
    Group {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
    },
    Project {
        folder: String,
        path: String,
        stack: Option<String>,
    },
}

#[derive(Deserialize)]
struct Request {
    id: String,
    #[serde(flatten)]
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Operation {
    Load,
    ImportRecent,
    NewGroup {
        name: String,
        parent: Option<u32>,
    },
    AddProject {
        parent: Option<u32>,
    },
    Rename {
        node: u32,
        name: String,
    },
    Move {
        node: u32,
        parent: Option<u32>,
        before: Option<u32>,
    },
    Remove {
        node: u32,
    },
    Open {
        node: u32,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    id: String,
    nodes: Option<Vec<Node>>,
    selected: Option<u32>,
    error: Option<String>,
    imported: Option<usize>,
}

impl Catalog {
    fn load() -> Result<Self, Error> {
        match host::storage::get(STORAGE_KEY)? {
            Some(value) => {
                serde_json::from_str(&value).map_err(|_| "无法读取已保存的项目树。".into())
            }
            None => Ok(Self::default()),
        }
    }

    fn save(&self) -> Result<(), Error> {
        let value = serde_json::to_string(self).map_err(|_| Error::from("无法保存项目树。"))?;
        host::storage::set(STORAGE_KEY, &value)
    }

    fn check_parent(&self, parent: Option<u32>) -> Result<(), Error> {
        if let Some(id) = parent
            && !self
                .nodes
                .iter()
                .any(|node| node.id == id && matches!(node.item, Item::Group { .. }))
        {
            return Err("找不到目标分组。".into());
        }
        Ok(())
    }

    fn add(&mut self, parent: Option<u32>, name: String, item: Item) -> Result<u32, Error> {
        self.check_parent(parent)?;
        self.last_id = self.last_id.checked_add(1).ok_or("项目条目过多。")?;
        self.nodes.push(Node {
            id: self.last_id,
            parent,
            name,
            item,
        });
        Ok(self.last_id)
    }

    fn rename(&mut self, id: u32, name: &str) -> Result<(), Error> {
        let node = self
            .nodes
            .iter_mut()
            .find(|node| node.id == id)
            .ok_or("找不到此条目。")?;
        node.name = match &node.item {
            Item::Project { folder, .. } if name.trim().is_empty() => folder.clone(),
            _ => checked_name(name)?,
        };
        Ok(())
    }

    fn move_project(
        &mut self,
        id: u32,
        parent: Option<u32>,
        before: Option<u32>,
    ) -> Result<(), Error> {
        self.check_parent(parent)?;
        let from = self
            .nodes
            .iter()
            .position(|node| node.id == id)
            .ok_or("找不到此工程。")?;
        if !matches!(self.nodes[from].item, Item::Project { .. }) {
            return Err("请拖动工程卡片。".into());
        }
        let to = match before {
            Some(sibling) => self
                .nodes
                .iter()
                .position(|node| node.id == sibling && node.parent == parent)
                .ok_or("目标位置已变化，请重新拖动。")?,
            None => self
                .nodes
                .iter()
                .rposition(|node| node.parent == parent)
                .map_or(self.nodes.len(), |index| index + 1),
        };
        let mut node = self.nodes.remove(from);
        node.parent = parent;
        self.nodes.insert(to - usize::from(from < to), node);
        Ok(())
    }

    fn project_path(&self, id: u32) -> Result<&str, Error> {
        self.nodes
            .iter()
            .find_map(|node| match &node.item {
                Item::Project { path, .. } if node.id == id => Some(path.as_str()),
                _ => None,
            })
            .ok_or_else(|| "找不到此工程。".into())
    }

    fn remove_project(&mut self, id: u32) -> Result<(), Error> {
        let path = self.project_path(id)?.to_owned();
        self.excluded_recent.insert(path);
        self.nodes.retain(|node| node.id != id);
        Ok(())
    }

    fn group_root_projects(&mut self) -> Result<(), Error> {
        let mut projects = BTreeMap::<String, Vec<u32>>::new();
        for node in self.nodes.iter().filter(|node| node.parent.is_none()) {
            if let Item::Project { path, .. } = &node.item
                && let Some(directory) = Path::new(path).parent().and_then(Path::to_str)
                && Path::new(directory).file_name().is_some()
            {
                projects.entry(directory.into()).or_default().push(node.id);
            }
        }

        for (directory, ids) in projects {
            let existing = self.nodes.iter().find_map(|node| match &node.item {
                Item::Group {
                    directory: Some(source),
                } if node.parent.is_none() && source == &directory => Some(node.id),
                _ => None,
            });
            let group = match existing {
                Some(id) => id,
                None if ids.len() > 1 => {
                    let Some(name) = Path::new(&directory)
                        .file_name()
                        .and_then(|name| name.to_str())
                    else {
                        continue;
                    };
                    let first = self
                        .nodes
                        .iter()
                        .position(|node| node.id == ids[0])
                        .ok_or("找不到待归组工程。")?;
                    let id = self.add(
                        None,
                        name.into(),
                        Item::Group {
                            directory: Some(directory),
                        },
                    )?;
                    // Replace the first matching card's root position with its new group.
                    self.nodes[first..].rotate_right(1);
                    id
                }
                None => continue,
            };
            for id in ids {
                self.move_project(id, Some(group), None)?;
            }
        }
        self.grouped_existing_root = true;
        Ok(())
    }

    fn fill_missing_stacks(&mut self) -> bool {
        let mut updated = false;
        for node in &mut self.nodes {
            if let Item::Project { path, stack, .. } = &mut node.item
                && stack.as_deref().is_none_or(|label| label == "Node.js")
                && let Some(label) = stack::detect(path)
                && stack.as_deref() != Some(label)
            {
                *stack = Some(label.into());
                updated = true;
            }
        }
        updated
    }
}

fn checked_name(value: &str) -> Result<String, Error> {
    let name = value.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err("请输入 1–80 个字符的名称。".into());
    }
    Ok(name.into())
}

fn add_project(parent: Option<u32>, ctx: &Invocation) -> Result<(Catalog, Option<u32>), Error> {
    let initial = ctx.project().and_then(|project| project.root().ok());
    let chosen = host::pick_directory("选择要添加的工程目录", initial.as_deref())?;
    let mut catalog = Catalog::load()?;
    let Some(path) = chosen else {
        return Ok((catalog, None));
    };
    let path = path.trim_end_matches(['/', '\\']);
    let folder = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty() && !name.ends_with(':'))
        .ok_or("请选择一个工程目录。")?;
    if catalog
        .nodes
        .iter()
        .any(|node| matches!(&node.item, Item::Project { path: existing, .. } if existing == path))
    {
        return Err("这个工程已在项目树中。".into());
    }
    let selected = catalog.add(
        parent,
        folder.into(),
        Item::Project {
            path: path.into(),
            folder: folder.into(),
            stack: stack::detect(path).map(str::to_owned),
        },
    )?;
    catalog.excluded_recent.remove(path);
    if parent.is_none() {
        catalog.group_root_projects()?;
    }
    catalog.save()?;
    Ok((catalog, Some(selected)))
}

fn handle(
    operation: Operation,
    ctx: &Invocation,
) -> Result<(Catalog, Option<u32>, Option<usize>), Error> {
    if let Operation::AddProject { parent } = operation {
        return add_project(parent, ctx).map(|(catalog, selected)| (catalog, selected, None));
    }
    let mut catalog = Catalog::load()?;
    let selected = match operation {
        Operation::Load => {
            let mut imported = None;
            if !catalog.imported_recent
                && let Ok(entries) = recent::read()
            {
                imported = Some(recent::merge(&mut catalog, entries)?);
                catalog.imported_recent = true;
            }
            let migration = !catalog.grouped_existing_root;
            if migration {
                catalog.group_root_projects()?;
            }
            if catalog.fill_missing_stacks() || imported.is_some() || migration {
                catalog.save()?;
            }
            return Ok((catalog, None, imported));
        }
        Operation::ImportRecent => {
            let imported = recent::merge(&mut catalog, recent::read()?)?;
            catalog.imported_recent = true;
            catalog.fill_missing_stacks();
            catalog.save()?;
            return Ok((catalog, None, Some(imported)));
        }
        Operation::NewGroup { name, parent } => Some(catalog.add(
            parent,
            checked_name(&name)?,
            Item::Group { directory: None },
        )?),
        Operation::Rename { node, name } => {
            catalog.rename(node, &name)?;
            Some(node)
        }
        Operation::Move {
            node,
            parent,
            before,
        } => {
            catalog.move_project(node, parent, before)?;
            Some(node)
        }
        Operation::Remove { node } => {
            catalog.remove_project(node)?;
            None
        }
        Operation::Open { node } => {
            let path = catalog.project_path(node)?;
            host::open_project(path, true)?;
            return Ok((catalog, Some(node), None));
        }
        Operation::AddProject { .. } => unreachable!(),
    };
    catalog.save()?;
    Ok((catalog, selected, None))
}

impl Views for ProjectTree {
    fn render(
        &mut self,
        _view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        Ok(View::message("工作区项目树"))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view != VIEW {
            return Ok(());
        }
        let ViewEvent::Message(text) = event else {
            return Ok(());
        };
        let request: Request =
            serde_json::from_str(&text).map_err(|_| Error::from("无法识别项目树操作。"))?;
        let reply = match handle(request.operation, ctx) {
            Ok((catalog, selected, imported)) => Reply {
                id: request.id,
                nodes: Some(catalog.nodes),
                selected,
                error: None,
                imported,
            },
            Err(error) => Reply {
                id: request.id,
                nodes: None,
                selected: None,
                error: Some(error.to_string()),
                imported: None,
            },
        };
        let text = serde_json::to_string(&reply).map_err(|_| Error::from("无法显示项目树。"))?;
        host::post_view_message(VIEW, &text)
    }
}

register_plugin!(ProjectTree, views);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;
    use serde_json::{Value, json};

    #[test]
    fn load_groups_legacy_roots_and_root_add_reuses_the_group() {
        let mock = MockHost::install().with_capabilities(&["storage"]);
        let ctx = mock.invocation();
        host::storage::set(STORAGE_KEY, r#"{"lastId":4,"importedRecent":true,"nodes":[
            {"id":1,"parent":null,"name":"档案前端","kind":"project","folder":"web","path":"/work/档案馆/web","stack":null},
            {"id":2,"parent":null,"name":"档案后端","kind":"project","folder":"api","path":"/work/档案馆/api","stack":null},
            {"id":3,"parent":null,"name":"手工分组","kind":"group"},
            {"id":4,"parent":3,"name":"旧工程","kind":"project","folder":"old","path":"/work/档案馆/old","stack":null}
        ]}"#).unwrap();
        let (catalog, _, _) = handle(Operation::Load, &ctx).unwrap();
        let group = catalog.nodes[0].id;
        assert_eq!(catalog.nodes[0].name, "档案馆");
        let child_names = |catalog: &Catalog, parent| {
            catalog
                .nodes
                .iter()
                .filter(|node| node.parent == Some(parent))
                .map(|node| node.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(child_names(&catalog, group), ["档案前端", "档案后端"]);
        assert_eq!(child_names(&catalog, 3), ["旧工程"]);
        assert!(catalog.grouped_existing_root);

        mock.answer_next_prompt(Some(&["/work/档案馆/mobile"]));
        let (catalog, _, _) = handle(Operation::AddProject { parent: None }, &ctx).unwrap();
        assert_eq!(
            child_names(&catalog, group),
            ["档案前端", "档案后端", "mobile"]
        );
        assert_eq!(child_names(&catalog, 3), ["旧工程"]);

        mock.answer_next_prompt(Some(&["/work/新项目/frontend"]));
        handle(Operation::AddProject { parent: None }, &ctx).unwrap();
        mock.answer_next_prompt(Some(&["/work/新项目/backend"]));
        let (catalog, _, _) = handle(Operation::AddProject { parent: None }, &ctx).unwrap();
        let new_group = catalog
            .nodes
            .iter()
            .find(|node| node.name == "新项目")
            .unwrap()
            .id;
        assert_eq!(child_names(&catalog, new_group), ["frontend", "backend"]);
    }

    #[test]
    fn move_persists_between_groups_and_reorders_within_a_group() {
        let _mock = MockHost::install().with_capabilities(&["storage"]);
        let mut catalog = Catalog::default();
        let a = catalog
            .add(None, "A".into(), Item::Group { directory: None })
            .unwrap();
        let b = catalog
            .add(None, "B".into(), Item::Group { directory: None })
            .unwrap();
        let add_project = |catalog: &mut Catalog, parent, name: &str| {
            catalog
                .add(
                    Some(parent),
                    name.into(),
                    Item::Project {
                        folder: name.into(),
                        path: format!("/work/{name}"),
                        stack: None,
                    },
                )
                .unwrap()
        };
        let web = add_project(&mut catalog, a, "web");
        let api = add_project(&mut catalog, b, "api");
        assert!(catalog.move_project(web, Some(b), Some(a)).is_err());
        catalog.move_project(web, None, Some(b)).unwrap();
        let roots = |catalog: &Catalog| {
            catalog
                .nodes
                .iter()
                .filter(|node| node.parent.is_none())
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(roots(&catalog), [a, web, b]);
        catalog.move_project(web, None, None).unwrap();
        assert_eq!(roots(&catalog), [a, b, web]);
        catalog.move_project(web, Some(b), Some(api)).unwrap();
        catalog.save().unwrap();
        let loaded = Catalog::load().unwrap();
        assert_eq!(roots(&loaded), [a, b]);
        let children = loaded
            .nodes
            .iter()
            .filter(|node| node.parent == Some(b))
            .map(|node| node.id)
            .collect::<Vec<_>>();
        assert_eq!(children, [web, api]);
    }

    #[test]
    fn sidebar_events_save_a_nested_tree_and_open_the_original_folder() {
        let mock = MockHost::install().with_capabilities(&["storage"]);
        let ctx = mock.invocation();
        let mut plugin = ProjectTree;
        let mut send = |op: Value| -> Value {
            plugin
                .handle(VIEW, ViewEvent::Message(op.to_string()), &ctx)
                .unwrap();
            let messages = mock.view_messages();
            let (view, text) = messages.last().unwrap();
            assert_eq!(view, VIEW);
            serde_json::from_str(text).unwrap()
        };
        let group =
            send(json!({"id":"a","op":"newGroup","name":"梁溪一期","parent":null}))["selected"]
                .clone();
        let nested =
            send(json!({"id":"b","op":"newGroup","name":"前端","parent":group}))["selected"]
                .clone();
        let path = "/work/梁溪一期/deliver-ledger-ui";
        mock.answer_next_prompt(Some(&[path]));
        let project = send(json!({"id":"c","op":"addProject","parent":null}))["selected"].clone();
        assert!(!project.is_null());
        assert!(
            send(json!({"id":"d","op":"move","node":project,"parent":nested}))["error"].is_null()
        );
        assert!(
            send(json!({"id":"e","op":"rename","node":project,"name":"台账前端"}))["error"]
                .is_null()
        );
        let catalog = send(json!({"id":"f","op":"load"}));
        let leaf = &catalog["nodes"][2];
        assert_eq!(leaf["parent"], nested);
        assert_eq!(leaf["name"], "台账前端");
        assert_eq!(leaf["folder"], "deliver-ledger-ui");
        assert!(send(json!({"id":"g","op":"open","node":project}))["error"].is_null());
        assert_eq!(mock.opened_projects(), [(path.to_owned(), true)]);
        assert!(send(json!({"id":"h","op":"remove","node":project}))["error"].is_null());
        assert_eq!(
            Catalog::load().unwrap().excluded_recent,
            BTreeSet::from([path.to_owned()])
        );
        mock.answer_next_prompt(Some(&[path]));
        assert!(send(json!({"id":"i","op":"addProject","parent":nested}))["error"].is_null());
        assert!(Catalog::load().unwrap().excluded_recent.is_empty());
    }
}
