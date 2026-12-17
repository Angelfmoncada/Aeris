//! UI Automation control types -> the role names the engine understands.

/// Role for a UIA control type id (UIA_*ControlTypeId values are stable, documented numbers).
pub fn role_for_control_type(id: i32) -> &'static str {
    match id {
        50000 => "button",
        50001 => "calendar",
        50002 => "checkbox",
        50003 => "combobox",
        50004 => "edit",
        50005 => "link",
        50006 => "image",
        50007 => "listitem",
        50008 => "list",
        50009 => "menu",
        50010 => "menubar",
        50011 => "menuitem",
        50012 => "progressbar",
        50013 => "radio",
        50014 => "scrollbar",
        50015 => "slider",
        50016 => "spinner",
        50017 => "statusbar",
        50018 => "tab",
        50019 => "tabitem",
        50020 => "text",
        50021 => "toolbar",
        50022 => "tooltip",
        50023 => "tree",
        50024 => "treeitem",
        50025 => "custom",
        50026 => "group",
        50027 => "thumb",
        50028 => "datagrid",
        50029 => "dataitem",
        50030 => "document",
        50031 => "splitbutton",
        50032 => "window",
        50033 => "pane",
        50034 => "header",
        50035 => "headeritem",
        50036 => "table",
        50037 => "titlebar",
        50038 => "separator",
        50039 => "semanticzoom",
        50040 => "appbar",
        _ => "unknown",
    }
}

/// Text fields whose content may be typed into without the real keyboard (window classes).
pub fn is_classic_edit_class(class_name: &str) -> bool {
    let c = class_name.to_ascii_lowercase();
    c == "edit" || c.starts_with("richedit")
}

/// Truncate to at most `max` characters (not bytes).
pub fn truncate_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => text[..cut].to_string(),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_control_types() {
        assert_eq!(role_for_control_type(50000), "button");
        assert_eq!(role_for_control_type(50004), "edit");
        assert_eq!(role_for_control_type(50019), "tabitem");
        assert_eq!(role_for_control_type(1), "unknown");
    }

    #[test]
    fn classic_edit_classes() {
        assert!(is_classic_edit_class("Edit"));
        assert!(is_classic_edit_class("RICHEDIT50W"));
        assert!(is_classic_edit_class("RichEditD2DPT"));
        assert!(!is_classic_edit_class("Chrome_RenderWidgetHostHWND"));
    }

    #[test]
    fn truncates_on_characters() {
        assert_eq!(truncate_chars("añoñé", 3), "año");
        assert_eq!(truncate_chars("ab", 5), "ab");
    }
}
