use std::collections::HashMap;
use std::fmt::Display;
use std::sync::{OnceLock, RwLock};

static CATALOG: OnceLock<HashMap<String, String>> = OnceLock::new();
static CURRENT_LANG: RwLock<&'static str> = RwLock::new("zh-CN");

fn catalog() -> &'static HashMap<String, String> {
    CATALOG.get_or_init(|| {
        let raw = include_str!("../../../shared/Yijian.Core/Resources/en-US.json");
        serde_json::from_str(raw).expect("valid en-US.json")
    })
}

pub fn set_language(value: &str) {
    let next = if value == "en-US" { "en-US" } else { "zh-CN" };
    if let Ok(mut guard) = CURRENT_LANG.write() {
        *guard = next;
    }
}

pub fn language() -> &'static str {
    CURRENT_LANG.read().map(|g| *g).unwrap_or("zh-CN")
}

pub fn t(key: &str) -> String {
    if language() == "en-US" {
        if let Some(val) = catalog().get(key) {
            return val.clone();
        }
    }
    key.to_string()
}

pub fn f1(key: &str, a: impl Display) -> String {
    t(key).replace("{0}", &a.to_string())
}

pub fn f2(key: &str, a: impl Display, b: impl Display) -> String {
    t(key)
        .replace("{0}", &a.to_string())
        .replace("{1}", &b.to_string())
}
