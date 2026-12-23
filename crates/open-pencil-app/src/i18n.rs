mod messages_core;
mod messages_ui;

use messages_core::CORE_MESSAGES;
use messages_ui::UI_MESSAGES;

pub const ALL_LOCALES: [Locale; 12] = [
    Locale::En,
    Locale::Ru,
    Locale::Ar,
    Locale::De,
    Locale::Es,
    Locale::Fr,
    Locale::It,
    Locale::Ja,
    Locale::Ko,
    Locale::Pl,
    Locale::PtBr,
    Locale::ZhCn,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    En,
    Ru,
    Ar,
    De,
    Es,
    Fr,
    It,
    Ja,
    Ko,
    Pl,
    PtBr,
    ZhCn,
}

impl Locale {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ru => "ru",
            Self::Ar => "ar",
            Self::De => "de",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::It => "it",
            Self::Ja => "ja",
            Self::Ko => "ko",
            Self::Pl => "pl",
            Self::PtBr => "pt-BR",
            Self::ZhCn => "zh-CN",
        }
    }

    #[must_use]
    pub const fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ru => "Русский",
            Self::Ar => "العربية",
            Self::De => "Deutsch",
            Self::Es => "Español",
            Self::Fr => "Français",
            Self::It => "Italiano",
            Self::Ja => "日本語",
            Self::Ko => "한국어",
            Self::Pl => "Polski",
            Self::PtBr => "Português (Brasil)",
            Self::ZhCn => "中文（简体）",
        }
    }

    #[must_use]
    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::Ar)
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim().replace('_', "-").to_ascii_lowercase();
        match normalized.as_str() {
            "en" | "en-us" | "en-gb" => Some(Self::En),
            "ru" | "ru-ru" => Some(Self::Ru),
            "ar" | "ar-sa" => Some(Self::Ar),
            "de" | "de-de" => Some(Self::De),
            "es" | "es-es" => Some(Self::Es),
            "fr" | "fr-fr" => Some(Self::Fr),
            "it" | "it-it" => Some(Self::It),
            "ja" | "ja-jp" => Some(Self::Ja),
            "ko" | "ko-kr" => Some(Self::Ko),
            "pl" | "pl-pl" => Some(Self::Pl),
            "pt-br" => Some(Self::PtBr),
            "zh-cn" | "zh-hans" | "zh" => Some(Self::ZhCn),
            _ => None,
        }
    }

    const fn translation_index(self) -> Option<usize> {
        match self {
            Self::En => None,
            Self::Ru => Some(0),
            Self::Ar => Some(1),
            Self::De => Some(2),
            Self::Es => Some(3),
            Self::Fr => Some(4),
            Self::It => Some(5),
            Self::Ja => Some(6),
            Self::Ko => Some(7),
            Self::Pl => Some(8),
            Self::PtBr => Some(9),
            Self::ZhCn => Some(10),
        }
    }
}

fn lookup(
    table: &[(&'static str, [&'static str; 11])],
    key: &str,
    locale: Locale,
) -> Option<&'static str> {
    let index = locale.translation_index()?;
    let row = table.iter().find(|(candidate, _)| *candidate == key)?;
    Some(row.1[index])
}

#[must_use]
pub fn t(locale: Locale, key: &'static str) -> &'static str {
    if locale == Locale::En {
        return key;
    }
    lookup(UI_MESSAGES, key, locale)
        .or_else(|| lookup(CORE_MESSAGES, key, locale))
        .unwrap_or(key)
}

#[must_use]
pub fn translate(locale: Locale, key: &str) -> String {
    if locale == Locale::En {
        return key.to_owned();
    }
    lookup(UI_MESSAGES, key, locale)
        .or_else(|| lookup(CORE_MESSAGES, key, locale))
        .unwrap_or(key)
        .to_owned()
}

#[must_use]
pub fn translate_arg(locale: Locale, key: &str, arg: &str) -> String {
    translate(locale, key).replace("{0}", arg)
}

#[must_use]
pub fn format(locale: Locale, key: &'static str, args: &[&str]) -> String {
    let mut out = t(locale, key).to_owned();
    for (index, arg) in args.iter().enumerate() {
        out = out.replace(&format!("{{{index}}}"), arg);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn locales_round_trip_and_have_labels() {
        let mut codes = HashSet::new();
        for locale in ALL_LOCALES {
            assert!(codes.insert(locale.code()));
            assert_eq!(Locale::parse(locale.code()), Some(locale));
            assert!(!locale.native_name().is_empty());
        }
        assert_eq!(Locale::parse("pt-br"), Some(Locale::PtBr));
        assert_eq!(Locale::parse("zh_CN"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("unknown"), None);
    }

    #[test]
    fn every_message_is_present_in_all_locales_and_not_empty() {
        for table in [UI_MESSAGES, CORE_MESSAGES] {
            let mut keys = HashSet::new();
            for (key, translations) in table {
                assert!(keys.insert(*key), "duplicate key {key}");
                assert!(!key.is_empty());
                for (index, text) in translations.iter().enumerate() {
                    assert!(
                        !text.trim().is_empty(),
                        "empty translation for {key} at {index}"
                    );
                }
            }
            for locale in ALL_LOCALES {
                for (key, _) in table {
                    assert!(
                        !t(locale, key).trim().is_empty(),
                        "missing {key} for {locale:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn only_arabic_is_rtl() {
        for locale in ALL_LOCALES {
            assert_eq!(locale.is_rtl(), locale == Locale::Ar);
        }
    }

    #[test]
    fn translations_override_english_and_format_arguments() {
        assert_eq!(t(Locale::En, "Settings"), "Settings");
        assert_eq!(t(Locale::Ru, "Settings"), "Настройки");
        assert_ne!(t(Locale::De, "Settings"), "Settings");
        assert_eq!(format(Locale::Ru, "Page {0}", &["3"]), "Страница 3");
        assert_eq!(format(Locale::En, "Page {0}", &["3"]), "Page 3");
    }

    #[test]
    fn lookup_does_not_translate_unknown_keys() {
        assert_eq!(translate(Locale::Ru, "Unknown key"), "Unknown key");
        assert_eq!(translate(Locale::Ru, "Settings"), "Настройки");
        assert_eq!(
            translate_arg(Locale::Ru, "More {0} tools", "Frame"),
            "Другие инструменты: Frame"
        );
        assert!(lookup(UI_MESSAGES, "Page 1", Locale::Ru).is_none());
        assert!(lookup(CORE_MESSAGES, "Page 1", Locale::Ru).is_some());
    }
}
