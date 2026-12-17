//! Element revalidation: before acting on `eN` from snapshot `sN`, the host compares what the
//! engine saw with the element's live state. Acting on something else is never acceptable.

use aeris_protocol::{Rect, UiElement};

/// Live state of an element, read right before acting.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ElementProbe {
    pub role: String,
    pub name: Option<String>,
    pub automation_id: Option<String>,
    pub rect: Rect,
    pub enabled: bool,
    pub password: bool,
    pub offscreen: bool,
    /// Top-level window that contains the element.
    pub window_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Revalidation {
    /// Same element; act at its current rect.
    Valid {
        rect: Rect,
    },
    /// It is not the element the engine saw any more (or it is not visible).
    Stale(String),
    Disabled,
    Password,
}

fn text(value: &Option<String>) -> &str {
    value.as_deref().map(str::trim).unwrap_or("")
}

/// Identity is role + automation id + name. Position may change (layout, scrolling): the fresh
/// rect is what input uses, so a move alone is not stale; an empty or off-screen rect is.
pub fn revalidate(seen: &UiElement, now: &ElementProbe) -> Revalidation {
    if now.password {
        return Revalidation::Password;
    }
    if seen.role != now.role {
        return Revalidation::Stale(format!(
            "element role changed ({} -> {})",
            seen.role, now.role
        ));
    }
    if seen.automation_id.is_some() && text(&seen.automation_id) != text(&now.automation_id) {
        return Revalidation::Stale("element automation id changed".into());
    }
    if text(&seen.name) != text(&now.name) {
        return Revalidation::Stale("element name changed".into());
    }
    if now.offscreen || now.rect.is_empty() {
        return Revalidation::Stale("element is not visible".into());
    }
    if !now.enabled {
        return Revalidation::Disabled;
    }
    Revalidation::Valid { rect: now.rect }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen() -> UiElement {
        UiElement {
            id: "e3".into(),
            role: "button".into(),
            name: Some("Guardar".into()),
            automation_id: Some("save".into()),
            rect: Rect::new(10.0, 10.0, 80.0, 24.0),
            enabled: true,
            ..Default::default()
        }
    }

    fn probe() -> ElementProbe {
        ElementProbe {
            role: "button".into(),
            name: Some("Guardar ".into()),
            automation_id: Some("save".into()),
            rect: Rect::new(40.0, 10.0, 80.0, 24.0),
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn same_element_is_valid_at_its_new_position() {
        assert_eq!(
            revalidate(&seen(), &probe()),
            Revalidation::Valid {
                rect: Rect::new(40.0, 10.0, 80.0, 24.0)
            }
        );
    }

    #[test]
    fn identity_changes_are_stale() {
        let p = ElementProbe {
            name: Some("Enviar".into()),
            ..probe()
        };
        assert!(matches!(revalidate(&seen(), &p), Revalidation::Stale(_)));
        let p = ElementProbe {
            role: "checkbox".into(),
            ..probe()
        };
        assert!(matches!(revalidate(&seen(), &p), Revalidation::Stale(_)));
        let p = ElementProbe {
            automation_id: None,
            ..probe()
        };
        assert!(matches!(revalidate(&seen(), &p), Revalidation::Stale(_)));
        let p = ElementProbe {
            offscreen: true,
            ..probe()
        };
        assert!(matches!(revalidate(&seen(), &p), Revalidation::Stale(_)));
        let p = ElementProbe {
            rect: Rect::default(),
            ..probe()
        };
        assert!(matches!(revalidate(&seen(), &p), Revalidation::Stale(_)));
    }

    #[test]
    fn disabled_and_password_are_reported() {
        assert_eq!(
            revalidate(
                &seen(),
                &ElementProbe {
                    enabled: false,
                    ..probe()
                }
            ),
            Revalidation::Disabled
        );
        // a field that became a password field is never acted on, whatever else matches
        assert_eq!(
            revalidate(
                &seen(),
                &ElementProbe {
                    password: true,
                    ..probe()
                }
            ),
            Revalidation::Password
        );
    }

    #[test]
    fn automation_id_absent_when_seen_is_not_compared() {
        let s = UiElement {
            automation_id: None,
            ..seen()
        };
        assert!(matches!(
            revalidate(&s, &probe()),
            Revalidation::Valid { .. }
        ));
    }
}
