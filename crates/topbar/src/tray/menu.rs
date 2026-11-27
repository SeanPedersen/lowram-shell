//! dbusmenu layout flattening (pure): the tree becomes a list of rows with an indent depth.

use std::collections::HashMap;
use zbus::OwnedVariant as OwnedValue;

const ROOT_DEPTH: u8 = 0;
const SEPARATOR_TYPE: &str = "separator";

#[derive(Clone, Debug, PartialEq)]
pub struct MenuEntry {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    pub depth: u8,
    /// Has submenu entries listed after it.
    pub submenu: bool,
}

pub type Properties = HashMap<String, OwnedValue>;

/// One node as delivered by `GetLayout`: id, properties, child nodes.
pub struct Node {
    pub id: i32,
    pub properties: Properties,
    pub children: Vec<Node>,
}

fn string_property(properties: &Properties, name: &str) -> Option<String> {
    properties.get(name).and_then(|value| <&str>::try_from(value).ok()).map(str::to_owned)
}

fn bool_property(properties: &Properties, name: &str, default: bool) -> bool {
    properties.get(name).and_then(|value| bool::try_from(value).ok()).unwrap_or(default)
}

/// Mnemonic markers (`_File`) are dropped; `__` stands for a literal underscore.
fn clean_label(raw: &str) -> String {
    let mut label = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '_' {
            label.push(ch);
        } else if chars.peek() == Some(&'_') {
            label.push('_');
            chars.next();
        }
    }
    label
}

fn push_entries(node: &Node, depth: u8, entries: &mut Vec<MenuEntry>) {
    for child in &node.children {
        let properties = &child.properties;
        if !bool_property(properties, "visible", true) {
            continue;
        }
        let separator = string_property(properties, "type").as_deref() == Some(SEPARATOR_TYPE);
        let label = string_property(properties, "label").map(|raw| clean_label(&raw)).unwrap_or_default();
        entries.push(MenuEntry {
            id: child.id,
            label,
            enabled: bool_property(properties, "enabled", true) && !separator,
            separator,
            depth,
            submenu: !child.children.is_empty(),
        });
        push_entries(child, depth.saturating_add(1), entries);
    }
}

pub fn flatten(root: &Node) -> Vec<MenuEntry> {
    let mut entries = Vec::new();
    push_entries(root, ROOT_DEPTH, &mut entries);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mnemonics_are_removed() {
        assert_eq!(clean_label("_Open __file"), "Open _file");
    }
}
