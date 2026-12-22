//! Command messages in English and German (MiniMessage templates, `{}` = escaped argument).

macro_rules! messages {
    ($($name:ident => ($en:expr, $de:expr),)*) => {
        /// Every message the commands print.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Msg {
            $($name,)*
        }

        impl Msg {
            /// All messages, for the parity tests.
            pub const ALL: &'static [Msg] = &[$(Msg::$name,)*];

            fn en(self) -> &'static str {
                match self {
                    $(Msg::$name => $en,)*
                }
            }

            fn de(self) -> &'static str {
                match self {
                    $(Msg::$name => $de,)*
                }
            }
        }
    };
}

// TODO(lang.rs): one message per reply of every command in commands.rs (see docs/TASKS.md).
messages! {
    Done => ("<green>Done.</green>", "<green>Erledigt.</green>"),
    UnknownSetting => (
        "<red>Unknown setting <white>{}</white>.</red>",
        "<red>Unbekannte Einstellung <white>{}</white>.</red>"
    ),
    SettingValue => (
        "<gray>{}:</gray> <white>{}</white>",
        "<gray>{}:</gray> <white>{}</white>"
    ),
    Toggled => (
        "<gray>Veinminer is now</gray> <white>{}</white><gray>.</gray>",
        "<gray>Veinminer ist jetzt</gray> <white>{}</white><gray>.</gray>"
    ),
    Failed => ("<red>{}</red>", "<red>{}</red>"),
}

/// A language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
}

impl Lang {
    /// `de` gives German, anything else English.
    #[must_use]
    pub fn from_code(code: &str) -> Self {
        if code.eq_ignore_ascii_case("de") {
            Self::De
        } else {
            Self::En
        }
    }
}

/// The template of a message.
#[must_use]
pub fn template(lang: Lang, m: Msg) -> &'static str {
    match lang {
        Lang::En => m.en(),
        Lang::De => m.de(),
    }
}

/// Escapes text so MiniMessage prints it literally.
fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| *c != '\u{a7}')
        .fold(String::with_capacity(text.len()), |mut out, c| {
            if c == '<' || c == '\\' {
                out.push('\\');
            }
            out.push(c);
            out
        })
}

fn fill(template: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    let mut next = args.iter();
    while let Some(at) = rest.find("{}") {
        out.push_str(&rest[..at]);
        if let Some(arg) = next.next() {
            out.push_str(&escape(arg));
        }
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out
}

/// The finished message for `lang` (`en`, `de`, anything else is English) with arguments.
#[must_use]
pub fn msg(lang: &str, m: Msg, args: &[&str]) -> String {
    fill(template(Lang::from_code(lang), m), args)
}

/// How many `{}` a template holds.
#[must_use]
pub fn slots(template: &str) -> usize {
    template.matches("{}").count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_has_both_languages_with_the_same_slots() {
        for &m in Msg::ALL {
            let en = template(Lang::En, m);
            let de = template(Lang::De, m);
            assert!(!en.is_empty() && !de.is_empty(), "{m:?} is empty");
            assert_eq!(slots(en), slots(de), "{m:?} differs in the placeholders");
        }
    }

    #[test]
    fn arguments_are_escaped() {
        assert!(msg("en", Msg::Failed, &["<red>x"]).contains("\\<red>x"));
    }
}
