//! Matching the app name the engine asked for ("word", "calculadora", "Google Chrome") against
//! the names of installed apps. Pure, so every adapter resolves names the same way.

fn fold_char(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        _ => c,
    }
}

/// Lower case, accents folded, whitespace collapsed and a trailing ".exe"/".app" removed.
pub fn fold_name(text: &str) -> String {
    let lower: String = text.trim().to_lowercase().chars().map(fold_char).collect();
    let joined = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    match joined
        .strip_suffix(".exe")
        .or_else(|| joined.strip_suffix(".app"))
    {
        Some(stem) => stem.trim_end().to_string(),
        None => joined,
    }
}

fn words(folded: &str) -> Vec<&str> {
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect()
}

/// How well an installed app's name matches the query: 3 exact, 2 it starts with the query's
/// words, 1 it contains them as whole words, 0 no match. Fragments of words never match
/// ("word" is not "WordPad").
pub fn match_score(candidate: &str, query: &str) -> u8 {
    let (c, q) = (fold_name(candidate), fold_name(query));
    if q.is_empty() || c.is_empty() {
        return 0;
    }
    if c == q {
        return 3;
    }
    if q.chars().count() < 2 {
        return 0;
    }
    let (cw, qw) = (words(&c), words(&q));
    if qw.is_empty() || qw.len() > cw.len() {
        return 0;
    }
    match cw.windows(qw.len()).position(|w| w == qw.as_slice()) {
        Some(0) => 2,
        Some(_) => 1,
        None => 0,
    }
}

/// Best match for the query: highest score, then the shortest name (the most specific app),
/// then alphabetical order, so the same installed apps always give the same answer.
pub fn best_match<'a, T>(
    items: &'a [T],
    name_of: impl Fn(&T) -> &str,
    query: &str,
) -> Option<&'a T> {
    items
        .iter()
        .map(|item| (match_score(name_of(item), query), item))
        .filter(|(score, _)| *score > 0)
        .max_by(|(sa, a), (sb, b)| {
            let (na, nb) = (name_of(a), name_of(b));
            sa.cmp(sb)
                .then_with(|| nb.chars().count().cmp(&na.chars().count()))
                .then_with(|| nb.cmp(na))
        })
        .map(|(_, item)| item)
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPS: [&str; 9] = [
        "Notepad++",
        "Notepad",
        "WordPad",
        "Word",
        "Microsoft Edge",
        "Microsoft Edge Dev",
        "Visual Studio Code",
        "Calculadora",
        "Python 3.12 Manuals (64-bit)",
    ];

    fn pick(query: &str) -> Option<&'static str> {
        best_match(&APPS, |a| a, query).copied()
    }

    #[test]
    fn folds_case_accents_spaces_and_extensions() {
        assert_eq!(
            fold_name("  Configuración   del  sistema "),
            "configuracion del sistema"
        );
        assert_eq!(fold_name("WINWORD.EXE"), "winword");
        assert_eq!(fold_name("Safari.app"), "safari");
    }

    #[test]
    fn exact_names_win_over_longer_ones() {
        assert_eq!(pick("notepad"), Some("Notepad"));
        assert_eq!(pick("Notepad++"), Some("Notepad++"));
        assert_eq!(pick("word"), Some("Word"));
        assert_eq!(pick("calculadora"), Some("Calculadora"));
    }

    #[test]
    fn whole_words_inside_names_match() {
        assert_eq!(pick("edge"), Some("Microsoft Edge"));
        assert_eq!(pick("code"), Some("Visual Studio Code"));
        assert_eq!(pick("studio code"), Some("Visual Studio Code"));
        assert_eq!(match_score("Microsoft Edge", "microsoft"), 2);
    }

    #[test]
    fn fragments_and_unknown_names_do_not_match() {
        assert_eq!(pick("pad"), None);
        assert_eq!(pick("calc"), None);
        assert_eq!(pick("x"), None);
        assert_eq!(pick(""), None);
        assert_eq!(pick("spotify"), None);
        assert_eq!(match_score("Word", "microsoft word"), 0);
    }
}
