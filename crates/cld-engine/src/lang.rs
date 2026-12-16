//! The language of the texts the engine writes (advice, labels, dates): French or English.
//!
//! A departure from "no global state": the language is a process-wide setting, chosen once by the
//! caller (`cld` resolves it from `CADENCE_LANG`, `config.toml` and the system locale) with
//! [`set`]. Threading it through every formatting function would touch hundreds of call sites for
//! no gain. Tests use [`set_for_thread`], which overrides it for the current thread only, so that
//! French and English tests can run in parallel.
//!
//! Write a text in both languages with [`tr!`](crate::tr): `tr!("{n} jours", "{n} days")` gives a
//! `String`; [`trs!`](crate::trs) gives a `&'static str` for literals without arguments.

use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Fr,
    En,
}

impl Lang {
    /// "fr", "fr_FR.UTF-8", "fr-CA"... are French; "en", "en_US"... English; anything else None.
    pub fn parse(s: &str) -> Option<Lang> {
        let s = s.trim().to_ascii_lowercase();
        let code = s.split(['_', '-', '.', '@']).next().unwrap_or("");
        match code {
            "fr" => Some(Lang::Fr),
            "en" => Some(Lang::En),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Fr => "fr",
            Lang::En => "en",
        }
    }
}

static GLOBAL: AtomicU8 = AtomicU8::new(0); // 0 French (the default), 1 English

thread_local! {
    static THREAD: Cell<Option<Lang>> = const { Cell::new(None) };
}

/// Sets the language for the whole process.
pub fn set(lang: Lang) {
    GLOBAL.store(if lang == Lang::En { 1 } else { 0 }, Ordering::Relaxed);
}

/// Overrides the language for the current thread (tests).
pub fn set_for_thread(lang: Option<Lang>) {
    THREAD.with(|t| t.set(lang));
}

pub fn get() -> Lang {
    THREAD.with(|t| t.get()).unwrap_or(if GLOBAL.load(Ordering::Relaxed) == 1 { Lang::En } else { Lang::Fr })
}

pub fn is_en() -> bool {
    get() == Lang::En
}

/// The language a user wants: `explicit` (CADENCE_LANG, then the `lang` key of config.toml) when
/// it is "fr" or "en", otherwise the system locale (LC_ALL, LC_MESSAGES, LANG): French when it is
/// French, English for anything else.
pub fn resolve(explicit: &[Option<&str>], locale_vars: &[Option<&str>]) -> Lang {
    for v in explicit.iter().flatten() {
        if let Some(l) = Lang::parse(v) {
            return l;
        }
    }
    for v in locale_vars.iter().flatten() {
        if v.is_empty() {
            continue;
        }
        return if Lang::parse(v) == Some(Lang::Fr) { Lang::Fr } else { Lang::En };
    }
    Lang::En
}

/// `tr!("texte {x}", "text {x}", x = ...)`: the French or the English `format!`, per [`get`].
#[macro_export]
macro_rules! tr {
    ($fr:literal, $en:literal $(,)?) => {
        if $crate::lang::is_en() { format!($en) } else { format!($fr) }
    };
    ($fr:literal, $en:literal, $($arg:tt)+) => {
        if $crate::lang::is_en() { format!($en, $($arg)+) } else { format!($fr, $($arg)+) }
    };
}

/// `trs!("texte", "text")`: the French or the English literal, as a `&'static str`.
#[macro_export]
macro_rules! trs {
    ($fr:literal, $en:literal $(,)?) => {
        if $crate::lang::is_en() { $en } else { $fr }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_prefers_explicit_then_locale() {
        assert_eq!(resolve(&[Some("en")], &[Some("fr_FR.UTF-8")]), Lang::En);
        assert_eq!(resolve(&[None, Some("fr")], &[Some("en_US.UTF-8")]), Lang::Fr);
        assert_eq!(resolve(&[Some("auto")], &[None, Some(""), Some("fr_CA.UTF-8")]), Lang::Fr);
        assert_eq!(resolve(&[], &[Some("de_DE.UTF-8")]), Lang::En);
        assert_eq!(resolve(&[], &[Some("C")]), Lang::En);
        assert_eq!(resolve(&[], &[]), Lang::En);
    }

    #[test]
    fn macros_follow_the_thread_language() {
        set_for_thread(Some(Lang::En));
        let n = 3;
        assert_eq!(tr!("{n} jours", "{n} days"), "3 days");
        assert_eq!(trs!("oui", "yes"), "yes");
        set_for_thread(Some(Lang::Fr));
        assert_eq!(tr!("{n} jours", "{n} days"), "3 jours");
        set_for_thread(None);
    }
}
