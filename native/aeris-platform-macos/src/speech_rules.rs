//! Voice selection and speaking rate for the native synthesizer. Portable so it is unit-tested
//! everywhere; only the macOS adapter uses it.

/// Longest text spoken at once (characters).
pub(crate) const MAX_TEXT: usize = 5000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VoiceInfo {
    pub identifier: String,
    pub name: String,
    /// BCP 47 tag ("es-ES").
    pub language: String,
    /// 1 default, 2 enhanced, 3 premium.
    pub quality: i64,
}

/// Region used when only a language is asked for.
fn default_region(primary: &str) -> Option<&'static str> {
    Some(match primary {
        "es" => "ES",
        "en" => "US",
        "fr" => "FR",
        "de" => "DE",
        "it" => "IT",
        "pt" => "BR",
        _ => return None,
    })
}

/// Normalized BCP 47 tag for a language the engine names ("es", "es_mx", "EN-us").
pub(crate) fn language_tag(language: &str) -> Option<String> {
    let cleaned = language.trim().replace('_', "-");
    let mut parts = cleaned.split('-');
    let primary = parts.next()?.to_ascii_lowercase();
    if !(2..=3).contains(&primary.len()) || !primary.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    match parts.next() {
        Some(region) if region.len() == 2 && region.bytes().all(|b| b.is_ascii_alphabetic()) => {
            Some(format!("{primary}-{}", region.to_ascii_uppercase()))
        }
        Some(_) => None,
        None => Some(match default_region(&primary) {
            Some(region) => format!("{primary}-{region}"),
            None => primary,
        }),
    }
}

fn primary_of(tag: &str) -> &str {
    tag.split(['-', '_']).next().unwrap_or(tag)
}

/// A voice by (part of) its name or its identifier first, else the best voice for the language:
/// the exact region if there is one, else any region of the language; higher quality wins.
pub(crate) fn pick_voice(
    voices: &[VoiceInfo],
    language: Option<&str>,
    voice: Option<&str>,
) -> Option<usize> {
    let wanted = voice
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty());
    if let Some(wanted) = wanted
        && let Some(i) = voices.iter().position(|v| {
            v.identifier.to_lowercase() == wanted || v.name.to_lowercase().contains(&wanted)
        })
    {
        return Some(i);
    }
    let tag = language.and_then(language_tag)?;
    let best = |matches: &dyn Fn(&VoiceInfo) -> bool| {
        voices
            .iter()
            .enumerate()
            .filter(|(_, v)| matches(v))
            .max_by(|a, b| a.1.quality.cmp(&b.1.quality).then(b.0.cmp(&a.0)))
            .map(|(i, _)| i)
    };
    let exact = tag.contains('-');
    let same_tag = |v: &VoiceInfo| v.language.replace('_', "-").eq_ignore_ascii_case(&tag);
    let same_language =
        |v: &VoiceInfo| primary_of(&v.language).eq_ignore_ascii_case(primary_of(&tag));
    if exact && let Some(i) = best(&same_tag) {
        return Some(i);
    }
    best(&same_language)
}

/// Synthesizer rate for a speed factor (1.0 = normal), within the synthesizer's range.
pub(crate) fn av_rate(rate: Option<f64>, min: f32, max: f32, default: f32) -> f32 {
    let factor = rate.filter(|r| r.is_finite() && *r > 0.0).unwrap_or(1.0);
    let span = (max - min).max(0.0);
    // One step of 1.0 in the factor moves half of the range above the default.
    let value = f64::from(default) + (factor - 1.0) * f64::from(span) * 0.25;
    (value as f32).clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(identifier: &str, name: &str, language: &str, quality: i64) -> VoiceInfo {
        VoiceInfo {
            identifier: identifier.into(),
            name: name.into(),
            language: language.into(),
            quality,
        }
    }

    fn voices() -> Vec<VoiceInfo> {
        vec![
            voice(
                "com.apple.voice.compact.en-US.Samantha",
                "Samantha",
                "en-US",
                1,
            ),
            voice(
                "com.apple.voice.compact.es-MX.Paulina",
                "Paulina",
                "es-MX",
                1,
            ),
            voice("com.apple.voice.compact.es-ES.Monica", "Mónica", "es-ES", 1),
            voice(
                "com.apple.voice.enhanced.es-ES.Monica",
                "Mónica (mejorada)",
                "es-ES",
                2,
            ),
            voice("com.apple.voice.compact.fr-FR.Thomas", "Thomas", "fr-FR", 1),
        ]
    }

    #[test]
    fn normalizes_language_tags() {
        assert_eq!(language_tag("es").as_deref(), Some("es-ES"));
        assert_eq!(language_tag("ES_mx").as_deref(), Some("es-MX"));
        assert_eq!(language_tag("en").as_deref(), Some("en-US"));
        assert_eq!(language_tag("pt").as_deref(), Some("pt-BR"));
        assert_eq!(language_tag("ja").as_deref(), Some("ja"));
        assert_eq!(language_tag("").as_deref(), None);
        assert_eq!(language_tag("spanish").as_deref(), None);
        assert_eq!(language_tag("es-419").as_deref(), None);
    }

    #[test]
    fn picks_by_name_or_identifier_first() {
        let v = voices();
        assert_eq!(pick_voice(&v, Some("es"), Some("thomas")), Some(4));
        assert_eq!(
            pick_voice(&v, None, Some("com.apple.voice.compact.es-MX.Paulina")),
            Some(1)
        );
        assert_eq!(pick_voice(&v, Some("fr"), Some("nobody")), Some(4));
    }

    #[test]
    fn picks_the_best_voice_of_the_language() {
        let v = voices();
        assert_eq!(pick_voice(&v, Some("es"), None), Some(3));
        assert_eq!(pick_voice(&v, Some("es-MX"), None), Some(1));
        assert_eq!(pick_voice(&v, Some("es-AR"), None), Some(3));
        assert_eq!(pick_voice(&v, Some("en"), None), Some(0));
        assert_eq!(pick_voice(&v, Some("de"), None), None);
        assert_eq!(pick_voice(&v, None, None), None);
    }

    #[test]
    fn maps_speed_factors_to_the_synthesizer_range() {
        assert_eq!(av_rate(None, 0.0, 1.0, 0.5), 0.5);
        assert_eq!(av_rate(Some(1.0), 0.0, 1.0, 0.5), 0.5);
        assert_eq!(av_rate(Some(2.0), 0.0, 1.0, 0.5), 0.75);
        assert_eq!(av_rate(Some(0.5), 0.0, 1.0, 0.5), 0.375);
        assert_eq!(av_rate(Some(9.0), 0.0, 1.0, 0.5), 1.0);
        assert_eq!(av_rate(Some(f64::NAN), 0.0, 1.0, 0.5), 0.5);
        assert_eq!(av_rate(Some(-1.0), 0.0, 1.0, 0.5), 0.5);
    }
}
