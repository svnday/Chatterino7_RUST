//! Tab groups (a Rust addition, not in the C++): tabs that share a group
//! name collapse into one item in the tab strip, which opens a list of
//! its tabs. Groups exist only through their tabs' `group` names.

use crate::layout::Tab;

/// One item in the tab strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StripItem {
    /// A tab outside any group, by index.
    Tab(usize),
    /// A group, at the place of its first shown tab, with the indexes of
    /// its shown tabs in order.
    Group { name: String, members: Vec<usize> },
    /// An expanded group's first item: its name, followed in the strip by
    /// its tabs as `Tab` items.
    GroupHeader { name: String, members: Vec<usize> },
}

/// Opens the groups that `expanded` names: each becomes a header followed
/// by its tabs.
pub fn expand_groups(items: Vec<StripItem>, expanded: impl Fn(&str) -> bool) -> Vec<StripItem> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            StripItem::Group { name, members } if expanded(&name) => {
                let tabs = members.clone();
                out.push(StripItem::GroupHeader { name, members });
                out.extend(tabs.into_iter().map(StripItem::Tab));
            }
            other => out.push(other),
        }
    }
    out
}

/// What is being dragged in the tab strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drag {
    /// A tab, by index: a tab of an expanded group moves only inside it.
    Tab(usize),
    /// A whole group, by name.
    Group(String),
}

/// Moves the dragged tab or group over the tab at `target`. A target in
/// another group stands for that whole group, so groups stay together.
/// Moving forward puts the dragged item after the target, moving back
/// before it, like `Notebook::rearrangePage`. Returns whether anything
/// moved.
pub fn drag_over(tabs: &mut Vec<Tab>, drag: &Drag, target: usize) -> bool {
    if target >= tabs.len() {
        return false;
    }
    let in_group = |name: &str| -> Vec<usize> {
        (0..tabs.len())
            .filter(|&i| tabs[i].group.as_deref() == Some(name))
            .collect()
    };
    let dragged = match drag {
        Drag::Tab(i) => {
            let Some(tab) = tabs.get(*i) else {
                return false;
            };
            // A grouped tab stays in its group.
            if tab.group.is_some() && tabs[target].group != tab.group {
                return false;
            }
            vec![*i]
        }
        Drag::Group(name) => in_group(name),
    };
    if dragged.is_empty() || dragged.contains(&target) {
        return false;
    }
    let target_span = match &tabs[target].group {
        Some(g) if !dragged.iter().all(|&i| tabs[i].group.as_ref() == Some(g)) => in_group(g),
        _ => vec![target],
    };
    if target_span.iter().any(|i| dragged.contains(i)) {
        return false;
    }
    let forward = dragged[0] < target_span[0];
    let anchor = if forward {
        target_span[target_span.len() - 1]
    } else {
        target_span[0]
    };
    let mut moved = Vec::with_capacity(dragged.len());
    let mut rest = Vec::with_capacity(tabs.len());
    for (i, tab) in tabs.drain(..).enumerate() {
        if dragged.contains(&i) {
            moved.push(tab);
        } else {
            rest.push((i, tab));
        }
    }
    let at = rest
        .iter()
        .position(|(i, _)| *i == anchor)
        .map_or(rest.len(), |p| if forward { p + 1 } else { p });
    let mut rest: Vec<Tab> = rest.into_iter().map(|(_, t)| t).collect();
    rest.splice(at..at, moved);
    *tabs = rest;
    true
}

/// The strip's items for the shown tabs (`shown[i]` for tab `i`) with
/// their `groups`.
pub fn strip_items(groups: &[Option<&str>], shown: &[bool]) -> Vec<StripItem> {
    let mut items: Vec<StripItem> = Vec::new();
    for (i, group) in groups.iter().enumerate() {
        if !shown.get(i).copied().unwrap_or(false) {
            continue;
        }
        match group {
            None => items.push(StripItem::Tab(i)),
            Some(name) => {
                let existing = items.iter_mut().find_map(|item| match item {
                    StripItem::Group { name: n, members } if n == name => Some(members),
                    _ => None,
                });
                match existing {
                    Some(members) => members.push(i),
                    None => items.push(StripItem::Group {
                        name: (*name).to_owned(),
                        members: vec![i],
                    }),
                }
            }
        }
    }
    items
}

/// The group names in use, in tab order.
pub fn group_names(tabs: &[Tab]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in tabs.iter().filter_map(|t| t.group.as_ref()) {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

/// Puts the tab at `index` in `group` (or takes it out with `None`) and
/// moves it next to the group's other tabs so groups stay together:
/// after the group's last tab when joining, after it when leaving. Returns
/// the tab's new index.
pub fn set_group(tabs: &mut Vec<Tab>, index: usize, group: Option<String>) -> usize {
    if index >= tabs.len() {
        return index;
    }
    let anchor_group = group.clone().or_else(|| tabs[index].group.clone());
    tabs[index].group = group;
    let Some(anchor_group) = anchor_group else {
        return index;
    };
    let last_other = tabs
        .iter()
        .enumerate()
        .filter(|(i, t)| *i != index && t.group.as_ref() == Some(&anchor_group))
        .map(|(i, _)| i)
        .next_back();
    let Some(last) = last_other else {
        return index;
    };
    let tab = tabs.remove(index);
    let to = if last > index { last } else { last + 1 };
    tabs.insert(to, tab);
    to
}

/// Renames a group; the name of another group merges the two. An empty
/// name changes nothing.
pub fn rename_group(tabs: &mut [Tab], from: &str, to: &str) -> bool {
    let to = to.trim();
    if to.is_empty() || to == from {
        return false;
    }
    for tab in tabs.iter_mut().filter(|t| t.group.as_deref() == Some(from)) {
        tab.group = Some(to.to_owned());
    }
    true
}

/// "Ungroup": the tabs stay where they are.
pub fn ungroup(tabs: &mut [Tab], name: &str) {
    for tab in tabs.iter_mut().filter(|t| t.group.as_deref() == Some(name)) {
        tab.group = None;
    }
}

/// The indexes of a group's tabs, highest first so they can be removed in
/// order.
pub fn members_descending(tabs: &[Tab], name: &str) -> Vec<usize> {
    let mut out: Vec<usize> = (0..tabs.len())
        .filter(|&i| tabs[i].group.as_deref() == Some(name))
        .collect();
    out.reverse();
    out
}

/// A free default name for a new group: "Group 1", "Group 2", ...
pub fn new_group_name(tabs: &[Tab]) -> String {
    (1..)
        .map(|n| format!("Group {n}"))
        .find(|name| !tabs.iter().any(|t| t.group.as_deref() == Some(name)))
        .expect("an unused name exists")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::SplitTree;

    fn tabs(groups: &[Option<&str>]) -> Vec<Tab> {
        groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let mut t = Tab::new(SplitTree::default());
                t.custom_title = Some(i.to_string());
                t.group = g.map(str::to_owned);
                t
            })
            .collect()
    }

    fn titles(tabs: &[Tab]) -> Vec<String> {
        tabs.iter()
            .map(|t| t.custom_title.clone().unwrap())
            .collect()
    }

    #[test]
    fn groups_collapse_at_their_first_tab() {
        let groups = [None, Some("a"), None, Some("a"), Some("b")];
        let items = strip_items(&groups, &[true; 5]);
        assert_eq!(
            items,
            vec![
                StripItem::Tab(0),
                StripItem::Group {
                    name: "a".into(),
                    members: vec![1, 3]
                },
                StripItem::Tab(2),
                StripItem::Group {
                    name: "b".into(),
                    members: vec![4]
                },
            ]
        );
        // A group with no shown tab is not in the strip.
        let items = strip_items(&groups, &[true, false, true, false, true]);
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn joining_moves_next_to_the_group() {
        let mut t = tabs(&[Some("a"), None, None, Some("a")]);
        let at = set_group(&mut t, 1, Some("a".into()));
        assert_eq!(titles(&t), ["0", "2", "3", "1"]);
        assert_eq!(at, 3);
        let mut t = tabs(&[None, Some("a"), None]);
        let at = set_group(&mut t, 0, Some("a".into()));
        assert_eq!(titles(&t), ["1", "0", "2"]);
        assert_eq!(at, 1);
        // A new group: the tab stays.
        let mut t = tabs(&[None, None]);
        assert_eq!(set_group(&mut t, 1, Some("new".into())), 1);
    }

    #[test]
    fn leaving_moves_after_the_group() {
        let mut t = tabs(&[Some("a"), Some("a"), Some("a"), None]);
        let at = set_group(&mut t, 0, None);
        assert_eq!(titles(&t), ["1", "2", "0", "3"]);
        assert_eq!(at, 2);
        assert_eq!(t[2].group, None);
    }

    #[test]
    fn renames_ungroups_and_names() {
        let mut t = tabs(&[Some("a"), Some("b"), Some("a")]);
        assert!(!rename_group(&mut t, "a", " "));
        assert!(rename_group(&mut t, "a", "c"));
        assert_eq!(group_names(&t), ["c", "b"]);
        assert_eq!(members_descending(&t, "c"), [2, 0]);
        // A taken name merges the groups.
        assert!(rename_group(&mut t, "b", "c"));
        assert_eq!(group_names(&t), ["c"]);
        ungroup(&mut t, "c");
        assert!(group_names(&t).is_empty());
        assert_eq!(new_group_name(&t), "Group 1");
    }

    #[test]
    fn expanded_groups_show_their_tabs() {
        let groups = [None, Some("a"), None, Some("a")];
        let items = expand_groups(strip_items(&groups, &[true; 4]), |n| n == "a");
        assert_eq!(
            items,
            vec![
                StripItem::Tab(0),
                StripItem::GroupHeader {
                    name: "a".into(),
                    members: vec![1, 3]
                },
                StripItem::Tab(1),
                StripItem::Tab(3),
                StripItem::Tab(2),
            ]
        );
    }

    #[test]
    fn dragging_a_group_moves_all_its_tabs() {
        let mut t = tabs(&[Some("a"), Some("a"), None, None]);
        assert!(drag_over(&mut t, &Drag::Group("a".into()), 2));
        assert_eq!(titles(&t), ["2", "0", "1", "3"]);
        assert!(drag_over(&mut t, &Drag::Group("a".into()), 0));
        assert_eq!(titles(&t), ["0", "1", "2", "3"]);
        // Over its own tabs: nothing.
        assert!(!drag_over(&mut t, &Drag::Group("a".into()), 1));
        // Over another group: passes the whole group.
        let mut t = tabs(&[Some("a"), Some("b"), Some("b"), None]);
        assert!(drag_over(&mut t, &Drag::Group("a".into()), 1));
        assert_eq!(titles(&t), ["1", "2", "0", "3"]);
    }

    #[test]
    fn dragging_a_tab_respects_groups() {
        // An ungrouped tab passes a group whole.
        let mut t = tabs(&[None, Some("a"), Some("a"), None]);
        assert!(drag_over(&mut t, &Drag::Tab(0), 1));
        assert_eq!(titles(&t), ["1", "2", "0", "3"]);
        assert!(drag_over(&mut t, &Drag::Tab(2), 0));
        assert_eq!(titles(&t), ["0", "1", "2", "3"]);
        // A grouped tab reorders inside its group only.
        assert!(drag_over(&mut t, &Drag::Tab(1), 2));
        assert_eq!(titles(&t), ["0", "2", "1", "3"]);
        assert!(!drag_over(&mut t, &Drag::Tab(1), 3));
        assert!(!drag_over(&mut t, &Drag::Tab(1), 1));
        // Plain tabs swap like before.
        let mut t = tabs(&[None, None, None]);
        assert!(drag_over(&mut t, &Drag::Tab(0), 2));
        assert_eq!(titles(&t), ["1", "2", "0"]);
    }
}
