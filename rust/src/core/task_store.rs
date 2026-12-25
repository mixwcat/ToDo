use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::strings::t;

const MAX_UNDO_EDITS: usize = 100;
const MAX_UNDO_TASKS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoTask {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub completed_at: i64,
    #[serde(default)]
    pub collapsed: bool,
}

impl TodoTask {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        parent_id: Option<&str>,
        done: bool,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            parent_id: parent_id.map(|s| s.to_string()),
            done,
            completed_at: 0,
            collapsed: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSnapshot {
    pub revision: i64,
    pub tasks: Vec<TodoTask>,
}

#[derive(Debug, Clone)]
pub struct TaskRow {
    pub task: TodoTask,
    pub depth: usize,
    pub has_children: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskDropMode {
    Before,
    After,
    Inside,
}

#[derive(Debug, Clone)]
enum UndoEdit {
    Rename { id: String, previous_title: String },
    Delete { removed: Vec<(TodoTask, usize)> },
}

impl UndoEdit {
    fn cost(&self) -> usize {
        match self {
            UndoEdit::Rename { .. } => 1,
            UndoEdit::Delete { removed } => removed.len(),
        }
    }

    fn apply(&self, items: &mut Vec<TodoTask>) -> Result<(), String> {
        match self {
            UndoEdit::Rename { id, previous_title } => {
                let i = find_idx(items, id)?;
                items[i].title = previous_title.clone();
            }
            UndoEdit::Delete { removed } => {
                for (task, idx) in removed {
                    let pos = (*idx).min(items.len());
                    items.insert(pos, task.clone());
                }
            }
        }
        Ok(())
    }
}

struct Inner {
    tasks: Vec<TodoTask>,
    revision: i64,
    last_completion: i64,
    undo_history: VecDeque<UndoEdit>,
    undo_tasks: usize,
    observers: Vec<Box<dyn Fn() + Send + Sync>>,
}

#[derive(Clone)]
pub struct TaskStore {
    inner: Arc<Mutex<Inner>>,
}

impl TaskStore {
    pub fn new(initial: Option<Vec<TodoTask>>) -> Result<Self, String> {
        let tasks = initial.unwrap_or_else(Self::samples);
        Self::validate(&tasks)?;
        let last_completion = tasks.iter().map(|t| t.completed_at).max().unwrap_or(0);
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                tasks,
                revision: 0,
                last_completion,
                undo_history: VecDeque::new(),
                undo_tasks: 0,
                observers: Vec::new(),
            })),
        })
    }

    pub fn samples() -> Vec<TodoTask> {
        vec![
            TodoTask::new("sample-1", "把今天的想法整理下来", None, false),
            TodoTask::new("sample-2", "完成 Todo 工具的第一个原型", None, false),
            TodoTask::new("sample-3", "梳理主要界面与交互", Some("sample-2"), true),
            TodoTask::new("sample-4", "试试右键，创建一个子任务", Some("sample-2"), false),
            TodoTask::new("sample-5", "读几页一直想看的书", None, false),
            TodoTask::new("sample-6", "出门走走，给自己充充电", None, true),
        ]
    }

    pub fn subscribe<F: Fn() + Send + Sync + 'static>(&self, f: F) {
        if let Ok(mut g) = self.inner.lock() {
            g.observers.push(Box::new(f));
        }
    }

    fn notify(&self) {
        if let Ok(g) = self.inner.lock() {
            for obs in &g.observers {
                obs();
            }
        }
    }

    pub fn snapshot(&self) -> TaskSnapshot {
        let g = self.inner.lock().unwrap();
        TaskSnapshot {
            revision: g.revision,
            tasks: g.tasks.clone(),
        }
    }

    pub fn can_undo(&self) -> bool {
        self.inner.lock().unwrap().undo_history.len() > 0
    }

    pub fn undo(&self) -> Result<bool, String> {
        {
            let mut g = self.inner.lock().unwrap();
            let Some(last) = g.undo_history.pop_back() else {
                return Ok(false);
            };
            let mut next = g.tasks.clone();
            last.apply(&mut next)?;
            Self::validate(&next)?;
            g.tasks = next;
            g.undo_tasks = g.undo_tasks.saturating_sub(last.cost());
            g.revision += 1;
        }
        self.notify();
        Ok(true)
    }

    pub fn normalize_title(text: &str) -> Result<String, String> {
        let trimmed = text.trim();
        let chars = trimmed.chars().count();
        if chars == 0 || chars > 200 {
            return Err(t("任务名称需为 1–200 个字符。"));
        }
        Ok(trimmed.to_string())
    }

    pub fn validate(items: &[TodoTask]) -> Result<(), String> {
        if items.len() > 20_000 {
            return Err(t("任务数量超过 20000 条。"));
        }
        let mut map = HashMap::with_capacity(items.len());
        for item in items {
            Self::normalize_title(&item.title)?;
            if item.id.trim().is_empty() || map.insert(item.id.as_str(), item).is_some() {
                return Err(t("任务 ID 无效或重复。"));
            }
        }
        for item in items {
            let mut visited = HashSet::new();
            visited.insert(item.id.as_str());
            let mut pid = item.parent_id.as_deref();
            while let Some(p) = pid {
                if !visited.insert(p) || visited.len() > 64 {
                    return Err(t("不能形成循环，任务最多支持 64 层。"));
                }
                let parent = map.get(p).ok_or_else(|| t("父任务不存在。"))?;
                pid = parent.parent_id.as_deref();
            }
        }
        Ok(())
    }

    fn change<F, U>(&self, mutate: F, undo_fn: Option<U>) -> Result<(), String>
    where
        F: FnOnce(&mut Vec<TodoTask>, &mut i64) -> Result<(), String>,
        U: FnOnce(&[TodoTask], &[TodoTask]) -> Option<UndoEdit>,
    {
        {
            let mut g = self.inner.lock().unwrap();
            let mut next = g.tasks.clone();
            let mut last_comp = g.last_completion;
            mutate(&mut next, &mut last_comp)?;
            Self::validate(&next)?;
            let edit = undo_fn.and_then(|f| f(&g.tasks, &next));
            g.tasks = next;
            g.last_completion = last_comp;
            if let Some(e) = edit {
                g.undo_tasks += e.cost();
                g.undo_history.push_back(e);
                while g.undo_history.len() > 1
                    && (g.undo_history.len() > MAX_UNDO_EDITS || g.undo_tasks > MAX_UNDO_TASKS)
                {
                    if let Some(first) = g.undo_history.pop_front() {
                        g.undo_tasks = g.undo_tasks.saturating_sub(first.cost());
                    }
                }
            }
            g.revision += 1;
        }
        self.notify();
        Ok(())
    }

    pub fn create(&self, title: &str, parent_id: Option<&str>) -> Result<TodoTask, String> {
        let norm = Self::normalize_title(title)?;
        let task = TodoTask::new(
            Uuid::new_v4().simple().to_string(),
            norm,
            parent_id,
            false,
        );
        let ret = task.clone();
        self.change(
            |list, _| {
                if let Some(pid) = parent_id {
                    let i = find_idx(list, pid)?;
                    list[i].collapsed = false;
                    reopen_ancestors(list, Some(pid))?;
                }
                list.push(task);
                Ok(())
            },
            None::<fn(&[TodoTask], &[TodoTask]) -> Option<UndoEdit>>,
        )?;
        Ok(ret)
    }

    pub fn update(
        &self,
        id: &str,
        title: Option<&str>,
        parent_id: Option<&str>,
        change_parent: bool,
    ) -> Result<(), String> {
        let new_title = match title {
            Some(s) => Some(Self::normalize_title(s)?),
            None => None,
        };
        let id_owned = id.to_string();
        self.change(
            |list, _| {
                let i = find_idx(list, &id_owned)?;
                if let Some(ref nt) = new_title {
                    list[i].title = nt.clone();
                }
                if change_parent {
                    list[i].parent_id = parent_id.map(|s| s.to_string());
                }
                Self::validate(list)?;
                if !list[i].done {
                    let pid = list[i].parent_id.clone();
                    reopen_ancestors(list, pid.as_deref())?;
                }
                Ok(())
            },
            Some(|before: &[TodoTask], after: &[TodoTask]| {
                let old = &before[find_idx(before, &id_owned).ok()?];
                let curr = &after[find_idx(after, &id_owned).ok()?];
                if old.title != curr.title {
                    Some(UndoEdit::Rename {
                        id: id_owned.clone(),
                        previous_title: old.title.clone(),
                    })
                } else {
                    None
                }
            }),
        )
    }

    pub fn complete(&self, id: &str, done: bool) -> Result<(), String> {
        let id_owned = id.to_string();
        self.change(
            |list, last_comp| {
                let i = find_idx(list, &id_owned)?;
                let now = Utc::now().timestamp_millis();
                *last_comp = now.max(*last_comp + 1);
                let ts = *last_comp;
                if done {
                    let mut selected = HashSet::new();
                    selected.insert(id_owned.clone());
                    loop {
                        let mut added = false;
                        for t in list.iter() {
                            if let Some(ref pid) = t.parent_id {
                                if selected.contains(pid) && selected.insert(t.id.clone()) {
                                    added = true;
                                }
                            }
                        }
                        if !added {
                            break;
                        }
                    }
                    for t in list.iter_mut() {
                        if selected.contains(&t.id) && !t.done {
                            t.done = true;
                            t.completed_at = ts;
                        }
                    }
                } else {
                    list[i].done = false;
                    list[i].completed_at = 0;
                    let pid = list[i].parent_id.clone();
                    reopen_ancestors(list, pid.as_deref())?;
                }
                Ok(())
            },
            None::<fn(&[TodoTask], &[TodoTask]) -> Option<UndoEdit>>,
        )
    }

    pub fn collapse(&self, id: &str, collapsed: bool) -> Result<(), String> {
        let id_owned = id.to_string();
        self.change(
            |list, _| {
                let i = find_idx(list, &id_owned)?;
                list[i].collapsed = collapsed;
                Ok(())
            },
            None::<fn(&[TodoTask], &[TodoTask]) -> Option<UndoEdit>>,
        )
    }

    pub fn move_task(&self, id: &str, target_id: &str, after: bool) -> Result<(), String> {
        let id_owned = id.to_string();
        let target_owned = target_id.to_string();
        self.change(
            |list, _| {
                let from = find_idx(list, &id_owned)?;
                let to = find_idx(list, &target_owned)?;
                if list[from].done || list[to].done || list[from].parent_id != list[to].parent_id {
                    return Err(t("只能调整同一层级的未完成任务。"));
                }
                if id_owned == target_owned {
                    return Ok(());
                }
                let item = list.remove(from);
                let to_new = find_idx(list, &target_owned)?;
                list.insert(to_new + if after { 1 } else { 0 }, item);
                Ok(())
            },
            None::<fn(&[TodoTask], &[TodoTask]) -> Option<UndoEdit>>,
        )
    }

    pub fn resolve_drop_mode(y: f32, height: f32) -> TaskDropMode {
        if height <= 0.0 {
            return TaskDropMode::Inside;
        }
        let edge = 18.0_f32.min(height * 0.28);
        if y < edge {
            TaskDropMode::Before
        } else if y > height - edge {
            TaskDropMode::After
        } else {
            TaskDropMode::Inside
        }
    }

    pub fn can_drop_list(list: &[TodoTask], id: &str, target_id: &str, mode: TaskDropMode) -> bool {
        if id.is_empty() || target_id.is_empty() || id == target_id {
            return false;
        }
        let mut map = HashMap::with_capacity(list.len());
        let mut from = None;
        let mut to = None;
        for t in list {
            map.insert(t.id.as_str(), t);
            if t.id == id {
                from = Some(t);
            }
            if t.id == target_id {
                to = Some(t);
            }
        }
        let (Some(from), Some(to)) = (from, to) else {
            return false;
        };
        if from.done || to.done {
            return false;
        }
        if mode == TaskDropMode::Inside && from.parent_id.as_deref() == Some(target_id) {
            return false;
        }
        let mut cursor = to.parent_id.as_deref();
        let mut steps = 0;
        while let Some(c) = cursor {
            if steps >= 64 {
                break;
            }
            steps += 1;
            if c == id {
                return false;
            }
            cursor = map.get(c).and_then(|p| p.parent_id.as_deref());
        }
        true
    }

    pub fn can_drop(&self, id: &str, target_id: &str, mode: TaskDropMode) -> bool {
        let g = self.inner.lock().unwrap();
        Self::can_drop_list(&g.tasks, id, target_id, mode)
    }

    pub fn drop_move(&self, id: &str, target_id: &str, mode: TaskDropMode) -> Result<(), String> {
        let id_owned = id.to_string();
        let target_owned = target_id.to_string();
        self.change(
            |list, _| {
                let from = find_idx(list, &id_owned)?;
                let to = find_idx(list, &target_owned)?;
                if list[from].done || list[to].done {
                    return Err(t("只能移动未完成的任务。"));
                }
                if !Self::can_drop_list(list, &id_owned, &target_owned, mode) {
                    if mode == TaskDropMode::Inside
                        && list[from].parent_id.as_deref() == Some(&target_owned)
                    {
                        return Ok(());
                    }
                    return Err(t("不能形成循环，任务最多支持 64 层。"));
                }
                if mode == TaskDropMode::Inside {
                    list[to].collapsed = false;
                    let mut item = list.remove(from);
                    item.parent_id = Some(target_owned.clone());
                    list.push(item);
                } else {
                    let target_parent = list[to].parent_id.clone();
                    let mut item = list.remove(from);
                    item.parent_id = target_parent;
                    let to_new = find_idx(list, &target_owned)?;
                    list.insert(to_new + if mode == TaskDropMode::After { 1 } else { 0 }, item);
                }
                Ok(())
            },
            None::<fn(&[TodoTask], &[TodoTask]) -> Option<UndoEdit>>,
        )
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let id_owned = id.to_string();
        self.change(
            |list, _| {
                find_idx(list, &id_owned)?;
                let mut selected = HashSet::new();
                selected.insert(id_owned.clone());
                loop {
                    let mut added = false;
                    for t in list.iter() {
                        if let Some(ref pid) = t.parent_id {
                            if selected.contains(pid) && selected.insert(t.id.clone()) {
                                added = true;
                            }
                        }
                    }
                    if !added {
                        break;
                    }
                }
                list.retain(|t| !selected.contains(&t.id));
                Ok(())
            },
            Some(|before: &[TodoTask], after: &[TodoTask]| {
                let remaining: HashSet<&str> = after.iter().map(|t| t.id.as_str()).collect();
                let removed: Vec<(TodoTask, usize)> = before
                    .iter()
                    .enumerate()
                    .filter(|(_, task)| !remaining.contains(task.id.as_str()))
                    .map(|(idx, task)| (task.clone(), idx))
                    .collect();
                Some(UndoEdit::Delete { removed })
            }),
        )
    }

    pub fn restore(&self, snapshot: &TaskSnapshot, expected_revision: i64) -> Result<bool, String> {
        {
            let mut g = self.inner.lock().unwrap();
            if g.revision != expected_revision {
                return Ok(false);
            }
            Self::validate(&snapshot.tasks)?;
            g.tasks = snapshot.tasks.clone();
            g.undo_history.clear();
            g.undo_tasks = 0;
            g.revision += 1;
        }
        self.notify();
        Ok(true)
    }

    pub fn visible(&self, show_completed: bool) -> Vec<TaskRow> {
        let all = self.snapshot().tasks;
        let mut groups: HashMap<String, Vec<TodoTask>> = HashMap::new();
        for task in all {
            let key = task.parent_id.clone().unwrap_or_default();
            groups.entry(key).or_default().push(task);
        }
        for list in groups.values_mut() {
            list.sort_by(|a, b| {
                a.done.cmp(&b.done).then_with(|| {
                    let ac = if a.done { a.completed_at } else { 0 };
                    let bc = if b.done { b.completed_at } else { 0 };
                    bc.cmp(&ac)
                })
            });
        }
        let mut rows = Vec::new();
        fn add(
            pid: &str,
            depth: usize,
            show_completed: bool,
            groups: &HashMap<String, Vec<TodoTask>>,
            rows: &mut Vec<TaskRow>,
        ) {
            let Some(children) = groups.get(pid) else {
                return;
            };
            for task in children {
                if task.done && !show_completed {
                    continue;
                }
                let has = groups.contains_key(&task.id);
                let collapsed = task.collapsed;
                let id = task.id.clone();
                rows.push(TaskRow {
                    task: task.clone(),
                    depth,
                    has_children: has,
                });
                if has && !collapsed {
                    add(&id, depth + 1, show_completed, groups, rows);
                }
            }
        }
        add("", 0, show_completed, &groups, &mut rows);
        rows
    }

    pub fn execute(&self, name: &str, args: &Value) -> Result<Value, String> {
        let obj = args
            .as_object()
            .ok_or_else(|| t("工具参数必须是对象。"))?;
        let allowed: &[&str] = match name {
            "list_tasks" => &[],
            "create_task" => &["title", "parentId"],
            "update_task" => &["id", "title", "parentId"],
            "set_task_completed" => &["id", "completed"],
            "move_task" => &["id", "targetId", "after"],
            "delete_task" => &["id"],
            _ => return Err(t("不支持的任务工具。")),
        };
        for key in obj.keys() {
            if !allowed.contains(&key.as_str()) {
                return Err(format!("{}{}", t("未知参数："), key));
            }
        }
        let get_str = |key: &str| -> Result<String, String> {
            obj.get(key)
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .ok_or_else(|| format!("{}{}", t("缺少字符串参数："), key))
        };
        let get_bool = |key: &str| -> Result<bool, String> {
            obj.get(key)
                .and_then(|v| v.as_bool())
                .ok_or_else(|| format!("{}{}", t("缺少布尔参数："), key))
        };
        let get_parent = || -> Result<Option<String>, String> {
            match obj.get("parentId") {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(format!("{}parentId", t("缺少字符串参数："))),
            }
        };

        match name {
            "list_tasks" => {
                return serde_json::to_value(self.snapshot()).map_err(|e| e.to_string());
            }
            "create_task" => {
                let title = get_str("title")?;
                let parent = get_parent()?;
                let created = self.create(&title, parent.as_deref())?;
                return serde_json::to_value(created).map_err(|e| e.to_string());
            }
            "update_task" => {
                let id = get_str("id")?;
                let title = if obj.contains_key("title") {
                    Some(get_str("title")?)
                } else {
                    None
                };
                let change_parent = obj.contains_key("parentId");
                let parent = get_parent()?;
                self.update(&id, title.as_deref(), parent.as_deref(), change_parent)?;
            }
            "set_task_completed" => {
                let id = get_str("id")?;
                let completed = get_bool("completed")?;
                self.complete(&id, completed)?;
            }
            "move_task" => {
                let id = get_str("id")?;
                let target_id = get_str("targetId")?;
                let after = if obj.contains_key("after") {
                    get_bool("after")?
                } else {
                    false
                };
                self.move_task(&id, &target_id, after)?;
            }
            "delete_task" => {
                let id = get_str("id")?;
                self.remove(&id)?;
            }
            _ => unreachable!(),
        }
        Ok(json!({ "ok": true, "revision": self.snapshot().revision }))
    }
}

fn find_idx(list: &[TodoTask], id: &str) -> Result<usize, String> {
    list.iter()
        .position(|t| t.id == id)
        .ok_or_else(|| t("任务不存在，请重新读取清单。"))
}

fn reopen_ancestors(list: &mut [TodoTask], id: Option<&str>) -> Result<(), String> {
    let mut current = id.map(|s| s.to_string());
    let mut visited = 0;
    while let Some(curr) = current {
        if visited > 64 {
            return Err(t("不能形成循环，任务最多支持 64 层。"));
        }
        visited += 1;
        let i = find_idx(list, &curr)?;
        list[i].done = false;
        list[i].completed_at = 0;
        current = list[i].parent_id.clone();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_complete_and_undo() {
        let store = TaskStore::new(Some(vec![])).unwrap();
        let p = store.create("Parent", None).unwrap();
        let c = store.create("Child", Some(&p.id)).unwrap();
        store.complete(&p.id, true).unwrap();
        assert!(store.snapshot().tasks.iter().all(|t| t.done));

        // Reopening child reopens parent
        store.complete(&c.id, false).unwrap();
        assert!(store.snapshot().tasks.iter().all(|t| !t.done));

        // Rename + undo
        store.update(&p.id, Some("Renamed"), None, false).unwrap();
        assert_eq!(store.snapshot().tasks[0].title, "Renamed");
        assert!(store.undo().unwrap());
        assert_eq!(store.snapshot().tasks[0].title, "Parent");

        // Delete + undo
        store.remove(&p.id).unwrap();
        assert!(store.snapshot().tasks.is_empty());
        assert!(store.undo().unwrap());
        assert_eq!(store.snapshot().tasks.len(), 2);
    }

    #[test]
    fn drop_move_into_subtask_and_cycle_guard() {
        let store = TaskStore::new(Some(vec![])).unwrap();
        let a = store.create("A", None).unwrap();
        let b = store.create("B", None).unwrap();
        assert!(store.can_drop(&b.id, &a.id, TaskDropMode::Inside));
        store.drop_move(&b.id, &a.id, TaskDropMode::Inside).unwrap();
        assert!(!store.can_drop(&a.id, &b.id, TaskDropMode::Inside));
        assert!(!store.can_drop(&b.id, &a.id, TaskDropMode::Inside));
        let vis = store.visible(true);
        assert_eq!(vis.len(), 2);
        assert_eq!(vis[0].depth, 0);
        assert_eq!(vis[1].depth, 1);
    }

    #[test]
    fn execute_tools_and_restore_revision_check() {
        let store = TaskStore::new(Some(vec![])).unwrap();
        let created = store
            .execute("create_task", &json!({ "title": "Alpha" }))
            .unwrap();
        let id = created.get("id").and_then(|v| v.as_str()).unwrap().to_string();

        let snap_before = store.snapshot();
        store
            .execute("update_task", &json!({ "id": id, "title": "Beta" }))
            .unwrap();
        store
            .execute("set_task_completed", &json!({ "id": id, "completed": true }))
            .unwrap();
        assert!(store.snapshot().tasks[0].done);

        let rev = store.snapshot().revision;
        assert!(!store.restore(&snap_before, rev - 1).unwrap());
        assert!(store.restore(&snap_before, rev).unwrap());
        assert_eq!(store.snapshot().tasks[0].title, "Alpha");
        assert!(!store.snapshot().tasks[0].done);

        assert!(store.execute("unknown_tool", &json!({})).is_err());
        assert!(store
            .execute("create_task", &json!({ "title": "X", "extra": 1 }))
            .is_err());
    }
}
