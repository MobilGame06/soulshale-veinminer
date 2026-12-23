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
    On => ("on", "an"),
    Off => ("off", "aus"),
    NoPermission => (
        "<red>You do not have permission to do that (<white>{}</white>).</red>",
        "<red>Dazu fehlt dir die Berechtigung (<white>{}</white>).</red>"
    ),
    PlayerOnly => (
        "<red>Only players can use this command.</red>",
        "<red>Nur Spieler können diesen Befehl benutzen.</red>"
    ),
    PlayerNotFound => (
        "<red>Player <white>{}</white> was not found.</red>",
        "<red>Spieler <white>{}</white> wurde nicht gefunden.</red>"
    ),
    InvalidSpec => (
        "<red><white>{}</white> is not a valid id. Use e.g. <white>minecraft:stone</white> or <white>#minecraft:logs</white>.</red>",
        "<red><white>{}</white> ist keine gültige ID. Nutze z. B. <white>minecraft:stone</white> oder <white>#minecraft:logs</white>.</red>"
    ),
    InvalidValue => (
        "<red>Invalid value <white>{}</white>.</red>",
        "<red>Ungültiger Wert <white>{}</white>.</red>"
    ),
    NotOverridable => (
        "<red>The setting <white>{}</white> cannot be overridden.</red>",
        "<red>Die Einstellung <white>{}</white> kann nicht überschrieben werden.</red>"
    ),
    BadValue => (
        "<red>Bad value for <white>{}</white>: {}</red>",
        "<red>Ungültiger Wert für <white>{}</white>: {}</red>"
    ),
    BadNumber => (
        "<red><white>{}</white> is not a number between 1 and 255.</red>",
        "<red><white>{}</white> ist keine Zahl zwischen 1 und 255.</red>"
    ),
    TooManyBlocks => (
        "<red>Too many blocks (at most {} at once).</red>",
        "<red>Zu viele Blöcke (höchstens {} auf einmal).</red>"
    ),
    PageOutOfRange => (
        "<red>There are only {} page(s).</red>",
        "<red>Es gibt nur {} Seite(n).</red>"
    ),
    PageFooter => (
        "<gray>Page {} of {}. Next: <white>{}</white></gray>",
        "<gray>Seite {} von {}. Weiter: <white>{}</white></gray>"
    ),
    ListEntry => ("<gray>-</gray> <white>{}</white>", "<gray>-</gray> <white>{}</white>"),
    MoreLines => ("<gray>... and {} more.</gray>", "<gray>... und {} weitere.</gray>"),
    BlocksTitle => (
        "<gold>Blocks for every tool ({}):</gold>",
        "<gold>Blöcke für jedes Werkzeug ({}):</gold>"
    ),
    BlocksEmpty => (
        "<gray>No blocks are set for every tool.</gray>",
        "<gray>Es sind keine Blöcke für jedes Werkzeug gesetzt.</gray>"
    ),
    BlockAdded => (
        "<green>Added <white>{}</white> to the block list.</green>",
        "<green><white>{}</white> zur Blockliste hinzugefügt.</green>"
    ),
    BlockRemoved => (
        "<green>Removed <white>{}</white> from the block list.</green>",
        "<green><white>{}</white> aus der Blockliste entfernt.</green>"
    ),
    GroupsTitle => ("<gold>Groups ({}):</gold>", "<gold>Gruppen ({}):</gold>"),
    GroupsEmpty => (
        "<gray>There are no groups. Try <white>/veinminer presets</white>.</gray>",
        "<gray>Es gibt keine Gruppen. Probiere <white>/veinminer presets</white>.</gray>"
    ),
    GroupLine => (
        "<gray>-</gray> <white>{}</white> <gray>({} blocks, {} tools, {} overrides)</gray>",
        "<gray>-</gray> <white>{}</white> <gray>({} Blöcke, {} Werkzeuge, {} Überschreibungen)</gray>"
    ),
    GroupCreated => (
        "<green>Created group <white>{}</white> with {} block(s).</green>",
        "<green>Gruppe <white>{}</white> mit {} Block/Blöcken erstellt.</green>"
    ),
    GroupDeleted => (
        "<green>Deleted group <white>{}</white>.</green>",
        "<green>Gruppe <white>{}</white> gelöscht.</green>"
    ),
    GroupExists => (
        "<red>A group named <white>{}</white> already exists.</red>",
        "<red>Eine Gruppe namens <white>{}</white> existiert bereits.</red>"
    ),
    GroupUnknown => (
        "<red>There is no group named <white>{}</white>.</red>",
        "<red>Es gibt keine Gruppe namens <white>{}</white>.</red>"
    ),
    GroupNameInvalid => (
        "<red>Invalid group name <white>{}</white>: use 1 to 32 letters, digits, <white>_ . -</white>.</red>",
        "<red>Ungültiger Gruppenname <white>{}</white>: 1 bis 32 Buchstaben, Ziffern, <white>_ . -</white>.</red>"
    ),
    GroupNameReserved => (
        "<red><white>{}</white> is a reserved word and cannot be a group name.</red>",
        "<red><white>{}</white> ist ein reserviertes Wort und kann kein Gruppenname sein.</red>"
    ),
    GroupInfoTitle => ("<gold>Group {}</gold>", "<gold>Gruppe {}</gold>"),
    GroupInfoBlocks => (
        "<gray>Blocks ({}):</gray> <white>{}</white>",
        "<gray>Blöcke ({}):</gray> <white>{}</white>"
    ),
    GroupInfoTools => (
        "<gray>Tools ({}):</gray> <white>{}</white>",
        "<gray>Werkzeuge ({}):</gray> <white>{}</white>"
    ),
    GroupInfoAnyTool => (
        "<gray>Tools:</gray> <white>every tool</white>",
        "<gray>Werkzeuge:</gray> <white>jedes Werkzeug</white>"
    ),
    GroupInfoOverrides => (
        "<gray>Overrides:</gray> <white>{}</white>",
        "<gray>Überschreibungen:</gray> <white>{}</white>"
    ),
    GroupInfoNoOverrides => (
        "<gray>Overrides:</gray> <white>none</white>",
        "<gray>Überschreibungen:</gray> <white>keine</white>"
    ),
    GroupBlockAdded => (
        "<green>Added <white>{}</white> to group <white>{}</white>.</green>",
        "<green><white>{}</white> zu Gruppe <white>{}</white> hinzugefügt.</green>"
    ),
    GroupBlockRemoved => (
        "<green>Removed <white>{}</white> from group <white>{}</white>.</green>",
        "<green><white>{}</white> aus Gruppe <white>{}</white> entfernt.</green>"
    ),
    GroupToolAdded => (
        "<green>Added tool <white>{}</white> to group <white>{}</white>.</green>",
        "<green>Werkzeug <white>{}</white> zu Gruppe <white>{}</white> hinzugefügt.</green>"
    ),
    GroupToolRemoved => (
        "<green>Removed tool <white>{}</white> from group <white>{}</white>.</green>",
        "<green>Werkzeug <white>{}</white> aus Gruppe <white>{}</white> entfernt.</green>"
    ),
    GroupOverrideSet => (
        "<green>Group <white>{}</white>: <white>{}</white> is now <white>{}</white>.</green>",
        "<green>Gruppe <white>{}</white>: <white>{}</white> ist jetzt <white>{}</white>.</green>"
    ),
    GroupOverrideUnset => (
        "<green>Group <white>{}</white>: override <white>{}</white> removed.</green>",
        "<green>Gruppe <white>{}</white>: Überschreibung <white>{}</white> entfernt.</green>"
    ),
    SettingsTitle => ("<gold>Settings:</gold>", "<gold>Einstellungen:</gold>"),
    ClientSettingsTitle => (
        "<gold>Client overrides:</gold>",
        "<gold>Client-Überschreibungen:</gold>"
    ),
    SettingSet => (
        "<green><white>{}</white> is now <white>{}</white>.</green>",
        "<green><white>{}</white> ist jetzt <white>{}</white>.</green>"
    ),
    ClientSettingSet => (
        "<green>Client override <white>{}</white> is now <white>{}</white>.</green>",
        "<green>Client-Überschreibung <white>{}</white> ist jetzt <white>{}</white>.</green>"
    ),
    ClientGroupsSet => (
        "<green>allowClientGroups is now <white>{}</white>.</green>",
        "<green>allowClientGroups ist jetzt <white>{}</white>.</green>"
    ),
    EnchantMaxLevelSet => (
        "<green>The highest enchant level is now <white>{}</white>.</green>",
        "<green>Die höchste Verzauberungsstufe ist jetzt <white>{}</white>.</green>"
    ),
    EnchantGiven => (
        "<green>Marked the tool of <white>{}</white> with level <white>{}</white>.</green>",
        "<green>Werkzeug von <white>{}</white> mit Stufe <white>{}</white> markiert.</green>"
    ),
    EnchantRemoved => (
        "<green>Removed the marker from the tool of <white>{}</white>.</green>",
        "<green>Markierung vom Werkzeug von <white>{}</white> entfernt.</green>"
    ),
    PresetsTitle => (
        "<gold>Presets (apply with <white>/veinminer presets [name]</white>):</gold>",
        "<gold>Vorlagen (anwenden mit <white>/veinminer presets [name]</white>):</gold>"
    ),
    PresetLine => (
        "<gray>-</gray> <white>{}</white> <gray>{} ({} groups)</gray>",
        "<gray>-</gray> <white>{}</white> <gray>{} ({} Gruppen)</gray>"
    ),
    PresetsNone => (
        "<gray>There are no presets.</gray>",
        "<gray>Es gibt keine Vorlagen.</gray>"
    ),
    PresetApplied => (
        "<green>Preset <white>{}</white> applied. Added groups: <white>{}</white></green>",
        "<green>Vorlage <white>{}</white> angewendet. Neue Gruppen: <white>{}</white></green>"
    ),
    PresetNothingNew => (
        "<gray>Preset <white>{}</white> is already applied, nothing was added.</gray>",
        "<gray>Vorlage <white>{}</white> ist schon angewendet, nichts hinzugefügt.</gray>"
    ),
    InfoTitle => ("<gold>Soulshale Veinminer {}</gold>", "<gold>Soulshale Veinminer {}</gold>"),
    InfoState => (
        "<gray>Status:</gray> <white>{}</white> <gray>| Groups:</gray> <white>{}</white> <gray>| Blocks:</gray> <white>{}</white>",
        "<gray>Status:</gray> <white>{}</white> <gray>| Gruppen:</gray> <white>{}</white> <gray>| Blöcke:</gray> <white>{}</white>"
    ),
    InfoRuntime => (
        "<gray>Running jobs:</gray> <white>{}</white> <gray>| Language:</gray> <white>{}</white> <gray>| Preview:</gray> <white>{}</white>",
        "<gray>Laufende Aufträge:</gray> <white>{}</white> <gray>| Sprache:</gray> <white>{}</white> <gray>| Vorschau:</gray> <white>{}</white>"
    ),
    InfoPlaceholdersOn => (
        "<gray>Placeholders:</gray> <white>registered ({})</white>",
        "<gray>Platzhalter:</gray> <white>registriert ({})</white>"
    ),
    InfoPlaceholdersOff => (
        "<gray>Placeholders:</gray> <white>not available</white>",
        "<gray>Platzhalter:</gray> <white>nicht verfügbar</white>"
    ),
    ReloadDone => (
        "<green>Reloaded: {} group(s), {} block(s).</green>",
        "<green>Neu geladen: {} Gruppe(n), {} Block/Blöcke.</green>"
    ),
    ReloadWarning => ("<yellow>Warning: {}</yellow>", "<yellow>Warnung: {}</yellow>"),
    ReloadFailed => (
        "<red>Reload failed, the old data stays active:</red>",
        "<red>Neuladen fehlgeschlagen, die alten Daten bleiben aktiv:</red>"
    ),
    ReloadError => ("<red>- {}</red>", "<red>- {}</red>"),
    PlayerEnabled => (
        "<green>Veinmining is on for you.</green>",
        "<green>Veinmining ist für dich an.</green>"
    ),
    PlayerDisabled => (
        "<yellow>Veinmining is off for you.</yellow>",
        "<yellow>Veinmining ist für dich aus.</yellow>"
    ),
    PreviewEnabled => (
        "<green>The mining preview is on.</green>",
        "<green>Die Abbau-Vorschau ist an.</green>"
    ),
    PreviewDisabled => (
        "<yellow>The mining preview is off.</yellow>",
        "<yellow>Die Abbau-Vorschau ist aus.</yellow>"
    ),
    HelpTitle => ("<gold>Veinminer commands:</gold>", "<gold>Veinminer-Befehle:</gold>"),
    HelpLine => (
        "<yellow>{}</yellow> <gray>- {}</gray>",
        "<yellow>{}</yellow> <gray>- {}</gray>"
    ),
    HelpNone => (
        "<gray>You may not use any Veinminer command.</gray>",
        "<gray>Du darfst keinen Veinminer-Befehl benutzen.</gray>"
    ),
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
    while let Some((before, after)) = rest.split_once("{}") {
        out.push_str(before);
        if let Some(arg) = next.next() {
            out.push_str(&escape(arg));
        }
        rest = after;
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

    #[test]
    fn escape_handles_backslashes_sections_and_unicode() {
        assert_eq!(escape("a\\b"), "a\\\\b");
        assert_eq!(escape("\u{a7}4red"), "4red");
        assert_eq!(escape("<<"), "\\<\\<");
        assert_eq!(escape("日本\u{1f600}"), "日本\u{1f600}");
        assert_eq!(escape(""), "");
    }

    #[test]
    fn missing_arguments_leave_the_slot_empty_and_extra_ones_are_ignored() {
        assert_eq!(
            msg("en", Msg::SettingValue, &["k"]),
            "<gray>k:</gray> <white></white>"
        );
        assert_eq!(msg("en", Msg::Failed, &["x", "y", "z"]), "<red>x</red>");
    }

    #[test]
    fn user_text_with_slot_markers_is_not_refilled() {
        let out = msg("en", Msg::SettingValue, &["{}", "{}"]);
        assert_eq!(out, "<gray>{}:</gray> <white>{}</white>");
    }

    #[test]
    fn unknown_language_codes_fall_back_to_english() {
        assert_eq!(Lang::from_code("fr"), Lang::En);
        assert_eq!(Lang::from_code("auto"), Lang::En);
        assert_eq!(Lang::from_code("DE"), Lang::De);
        assert_eq!(msg("xx", Msg::Done, &[]), msg("en", Msg::Done, &[]));
        assert_ne!(msg("de", Msg::Done, &[]), msg("en", Msg::Done, &[]));
    }

    #[test]
    fn all_lists_every_message_once() {
        let mut seen = std::collections::HashSet::new();
        for m in Msg::ALL {
            assert!(seen.insert(format!("{m:?}")), "{m:?} twice");
        }
        assert!(Msg::ALL.len() > 50);
    }

    #[test]
    fn templates_use_only_plain_slots() {
        for &m in Msg::ALL {
            for lang in [Lang::En, Lang::De] {
                let t = template(lang, m);
                assert!(
                    !t.contains("{0}") && !t.contains("{1}") && !t.contains("%s"),
                    "{m:?}"
                );
                assert_eq!(t.matches('{').count(), t.matches('}').count(), "{m:?}");
                assert_eq!(t.matches('{').count(), slots(t), "{m:?}");
            }
        }
    }
}
