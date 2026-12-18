//! Accessibility (AX) roles mapped to the engine's role vocabulary, the actions each kind of
//! element offers, and which elements carry a value worth reading. Portable so it is unit-tested
//! everywhere; only the macOS adapter uses it.

use aeris_protocol::ElementAction;

/// Subrole of secure text fields (`kAXSecureTextFieldSubrole`).
pub(crate) const SECURE_SUBROLE: &str = "AXSecureTextField";

/// Engine role for an AX role and subrole. Roles the engine has no use for map to "unknown".
pub(crate) fn engine_role(role: &str, subrole: Option<&str>) -> &'static str {
    match (role, subrole.unwrap_or_default()) {
        ("AXRadioButton", "AXTabButton") => "tabitem",
        ("AXRow", "AXOutlineRow") => "treeitem",
        ("AXRow", "AXTableRow") => "dataitem",
        ("AXGroup", "AXTabPanel") => "pane",
        (role, _) => base_role(role),
    }
}

fn base_role(role: &str) -> &'static str {
    match role {
        "AXButton" | "AXMenuButton" | "AXDisclosureTriangle" | "AXColorWell" => "button",
        "AXPopUpButton" | "AXComboBox" => "combobox",
        "AXTextField" | "AXTextArea" | "AXSecureTextField" | "AXDateField" | "AXTimeField" => {
            "edit"
        }
        "AXStaticText" | "AXHelpTag" => "text",
        "AXCheckBox" => "checkbox",
        "AXRadioButton" => "radio",
        "AXLink" => "link",
        "AXImage" => "image",
        "AXGroup"
        | "AXRadioGroup"
        | "AXSegmentedControl"
        | "AXColumn"
        | "AXProgressIndicator"
        | "AXBusyIndicator"
        | "AXLevelIndicator"
        | "AXRelevanceIndicator" => "group",
        "AXTabGroup" => "tab",
        "AXWindow" | "AXSheet" => "window",
        "AXToolbar" => "toolbar",
        "AXList" => "list",
        "AXRow" => "listitem",
        "AXCell" => "cell",
        "AXTable" | "AXGrid" => "table",
        "AXOutline" | "AXBrowser" => "tree",
        "AXScrollArea" | "AXSplitGroup" | "AXLayoutArea" | "AXPopover" | "AXDrawer" => "pane",
        "AXScrollBar" => "scrollbar",
        "AXSlider" => "slider",
        "AXIncrementor" | "AXStepper" => "spinner",
        "AXMenuBar" => "menubar",
        "AXMenuBarItem" | "AXMenuItem" => "menuitem",
        "AXMenu" => "menu",
        "AXWebArea" => "document",
        "AXHeading" => "header",
        _ => "unknown",
    }
}

pub(crate) fn is_secure(role: &str, subrole: Option<&str>) -> bool {
    role == SECURE_SUBROLE || subrole == Some(SECURE_SUBROLE)
}

/// Text fields that hold a single line (typing a newline there would submit or be dropped).
pub(crate) fn is_single_line(role: &str) -> bool {
    matches!(
        role,
        "AXTextField" | "AXComboBox" | "AXDateField" | "AXTimeField"
    )
}

/// Elements whose `AXValue` is worth reading (never asked for secure fields).
pub(crate) fn reads_value(role: &str) -> bool {
    matches!(
        role,
        "AXStaticText"
            | "AXTextField"
            | "AXTextArea"
            | "AXComboBox"
            | "AXCheckBox"
            | "AXRadioButton"
            | "AXSlider"
            | "AXIncrementor"
            | "AXProgressIndicator"
            | "AXLevelIndicator"
            | "AXDisclosureTriangle"
            | "AXPopUpButton"
            | "AXDateField"
            | "AXTimeField"
            | "AXHeading"
    )
}

/// Elements whose `AXValue` is their on/off state.
pub(crate) fn value_is_state(role: &str) -> bool {
    matches!(
        role,
        "AXCheckBox" | "AXRadioButton" | "AXDisclosureTriangle"
    )
}

/// On/off state of a checkbox-like value (mixed and unknown states give `None`).
pub(crate) fn toggle_state(value: Option<i64>) -> Option<bool> {
    match value {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    }
}

/// What Aeris can do to an element of this engine role through accessibility.
pub(crate) fn actions_for(engine_role: &str, ax_role: &str) -> Vec<ElementAction> {
    use ElementAction::{Collapse, Expand, Focus, Invoke, Scroll, Select, SetValue, Toggle};
    match engine_role {
        "button" | "link" | "menuitem" if ax_role == "AXMenuBarItem" => vec![Invoke, Expand],
        "button" | "link" | "menuitem" => vec![Invoke],
        "checkbox" => vec![Toggle],
        "radio" | "tabitem" | "listitem" | "dataitem" | "cell" => vec![Select],
        "treeitem" => vec![Select, Expand, Collapse],
        "combobox" if ax_role == "AXComboBox" => vec![Expand, Collapse, SetValue, Focus],
        "combobox" => vec![Expand, Collapse],
        "edit" => vec![SetValue, Focus],
        "slider" | "spinner" => vec![SetValue],
        "pane" if ax_role == "AXScrollArea" => vec![Scroll],
        "list" | "table" | "tree" | "document" => vec![Scroll, Focus],
        "window" => vec![Focus],
        _ => Vec::new(),
    }
}

/// At most `max` characters (not bytes) of `text`.
pub(crate) fn truncate_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => text[..cut].to_string(),
        None => text.to_string(),
    }
}

/// Trimmed text, or `None` when nothing is left.
pub(crate) fn non_empty(text: Option<String>, max: usize) -> Option<String> {
    text.map(|t| truncate_chars(t.trim(), max))
        .filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_roles_to_the_engine_vocabulary() {
        assert_eq!(engine_role("AXButton", None), "button");
        assert_eq!(engine_role("AXTextField", Some("AXSearchField")), "edit");
        assert_eq!(engine_role("AXTextField", Some(SECURE_SUBROLE)), "edit");
        assert_eq!(engine_role("AXRadioButton", Some("AXTabButton")), "tabitem");
        assert_eq!(engine_role("AXRadioButton", None), "radio");
        assert_eq!(engine_role("AXRow", Some("AXOutlineRow")), "treeitem");
        assert_eq!(engine_role("AXRow", Some("AXTableRow")), "dataitem");
        assert_eq!(engine_role("AXRow", None), "listitem");
        assert_eq!(engine_role("AXPopUpButton", None), "combobox");
        assert_eq!(engine_role("AXMenuBarItem", None), "menuitem");
        assert_eq!(engine_role("AXWebArea", None), "document");
        assert_eq!(engine_role("AXCheckBox", Some("AXSwitch")), "checkbox");
        assert_eq!(engine_role("AXSplitter", None), "unknown");
        assert_eq!(engine_role("", None), "unknown");
    }

    #[test]
    fn secure_fields_are_recognized_by_role_or_subrole() {
        assert!(is_secure("AXTextField", Some(SECURE_SUBROLE)));
        assert!(is_secure(SECURE_SUBROLE, None));
        assert!(!is_secure("AXTextField", Some("AXSearchField")));
        assert!(!is_secure("AXTextArea", None));
    }

    #[test]
    fn values_and_states() {
        assert!(reads_value("AXStaticText"));
        assert!(reads_value("AXCheckBox"));
        assert!(!reads_value("AXWebArea"));
        assert!(!reads_value("AXButton"));
        assert!(value_is_state("AXCheckBox"));
        assert!(!value_is_state("AXSlider"));
        assert_eq!(toggle_state(Some(1)), Some(true));
        assert_eq!(toggle_state(Some(0)), Some(false));
        assert_eq!(toggle_state(Some(2)), None);
        assert_eq!(toggle_state(None), None);
    }

    #[test]
    fn actions_follow_the_kind_of_element() {
        use ElementAction::*;
        assert_eq!(actions_for("button", "AXButton"), vec![Invoke]);
        assert_eq!(
            actions_for("menuitem", "AXMenuBarItem"),
            vec![Invoke, Expand]
        );
        assert_eq!(actions_for("checkbox", "AXCheckBox"), vec![Toggle]);
        assert_eq!(actions_for("edit", "AXTextField"), vec![SetValue, Focus]);
        assert_eq!(
            actions_for("treeitem", "AXRow"),
            vec![Select, Expand, Collapse]
        );
        assert_eq!(actions_for("pane", "AXScrollArea"), vec![Scroll]);
        assert!(actions_for("pane", "AXSplitGroup").is_empty());
        assert!(actions_for("text", "AXStaticText").is_empty());
        assert_eq!(
            actions_for("combobox", "AXPopUpButton"),
            vec![Expand, Collapse]
        );
    }

    #[test]
    fn truncates_characters_not_bytes() {
        assert_eq!(truncate_chars("añoñe", 3), "año");
        assert_eq!(truncate_chars("abc", 10), "abc");
        assert_eq!(truncate_chars("", 2), "");
        assert_eq!(non_empty(Some("  hola  ".into()), 10), Some("hola".into()));
        assert_eq!(non_empty(Some("   ".into()), 10), None);
        assert_eq!(non_empty(None, 10), None);
    }

    #[test]
    fn single_line_fields() {
        assert!(is_single_line("AXTextField"));
        assert!(!is_single_line("AXTextArea"));
    }
}
