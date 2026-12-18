//! Language of the tray / menu bar labels: `DesktopConfig.language`, or the system language
//! for "auto" (Spanish for any `es*` locale, English otherwise).

use crate::config::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiLang {
    Es,
    En,
}

pub fn resolve(language: Language, system_locale: Option<&str>) -> UiLang {
    match language {
        Language::Es => UiLang::Es,
        Language::En => UiLang::En,
        Language::Auto => match system_locale {
            Some(locale) if locale.to_ascii_lowercase().starts_with("es") => UiLang::Es,
            _ => UiLang::En,
        },
    }
}

/// The language to use now, reading the system locale for "auto".
pub fn current(language: Language) -> UiLang {
    resolve(language, sys_locale::get_locale().as_deref())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayLabels {
    pub open: &'static str,
    pub assistant: &'static str,
    pub pause: &'static str,
    pub stop: &'static str,
    pub quit: &'static str,
}

pub fn tray_labels(lang: UiLang) -> TrayLabels {
    match lang {
        UiLang::Es => TrayLabels {
            open: "Abrir Aeris",
            assistant: "Mostrar/ocultar asistente",
            pause: "Pausar tarea",
            stop: "Parada de emergencia",
            quit: "Salir",
        },
        UiLang::En => TrayLabels {
            open: "Open Aeris",
            assistant: "Show/hide assistant",
            pause: "Pause task",
            stop: "Emergency stop",
            quit: "Quit",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_languages_win() {
        assert_eq!(resolve(Language::Es, Some("en-US")), UiLang::Es);
        assert_eq!(resolve(Language::En, Some("es-ES")), UiLang::En);
    }

    #[test]
    fn auto_follows_the_system_locale() {
        assert_eq!(resolve(Language::Auto, Some("es-ES")), UiLang::Es);
        assert_eq!(resolve(Language::Auto, Some("es_MX")), UiLang::Es);
        assert_eq!(resolve(Language::Auto, Some("ES")), UiLang::Es);
        assert_eq!(resolve(Language::Auto, Some("en-GB")), UiLang::En);
        assert_eq!(resolve(Language::Auto, Some("fr-FR")), UiLang::En);
        assert_eq!(resolve(Language::Auto, None), UiLang::En);
    }

    #[test]
    fn labels_match_the_menu_specification() {
        let es = tray_labels(UiLang::Es);
        assert_eq!(
            [es.open, es.assistant, es.pause, es.stop, es.quit],
            [
                "Abrir Aeris",
                "Mostrar/ocultar asistente",
                "Pausar tarea",
                "Parada de emergencia",
                "Salir"
            ]
        );
        assert_eq!(tray_labels(UiLang::En).open, "Open Aeris");
    }
}
