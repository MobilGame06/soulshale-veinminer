//! The enchantment-like marker: persistent item data holding a level (host-sdk.md section 3).
//!
//! The marker is the persistent item data value [`MARKER_KEY`] (an int, saved in
//! `minecraft:custom_data`) plus one lore line `Veinminer <level>`. The rules (`passes`,
//! `clamp_level`, roman numerals, lore list editing) are SDK-free and unit tested; the SDK part
//! at the bottom only reads and writes the item.

use soulshale_plugin::prelude::*;

use crate::engine::Tool;

/// Persistent item data key of the marker level.
pub const MARKER_KEY: &str = "soulshale_veinminer:level";

/// Word that starts the lore line.
const LORE_PREFIX: &str = "Veinminer ";

/// Level of the marker on `tool` (0 = none).
#[must_use]
pub fn level_of(tool: &Tool) -> u32 {
    tool.marker_level
}

/// Whether the tool passes the enchant check: `min_level == 0` disables it, otherwise the marker
/// level must be `>= min_level` (and is capped to `max_level` by the writer).
#[must_use]
pub fn passes(marker_level: u32, min_level: u32, max_level: u32) -> bool {
    let _ = max_level;
    min_level == 0 || marker_level >= min_level
}

/// What `/veinminer enchant give` writes: clamps `level` to `1..=max_level`.
#[must_use]
pub fn clamp_level(level: u32, max_level: u32) -> u32 {
    level.clamp(1, max_level.max(1))
}

/// Roman numeral of `level` for 1..=10, `None` otherwise.
#[must_use]
pub fn roman(level: u32) -> Option<&'static str> {
    const R: [&str; 10] = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    usize::try_from(level)
        .ok()
        .and_then(|l| l.checked_sub(1))
        .and_then(|i| R.get(i).copied())
}

/// Lore line text for a marked item, e.g. `Veinminer II` (roman numerals up to 10, else digits).
#[must_use]
pub fn lore_line(level: u32) -> String {
    match roman(level) {
        Some(r) => format!("{LORE_PREFIX}{r}"),
        None => format!("{LORE_PREFIX}{level}"),
    }
}

/// Converts a stored int to a level: negative values mean none.
#[must_use]
pub fn level_from_stored(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

/// Splits an SNBT list `[a,b,c]` into its top-level elements (quotes, escapes and nesting are
/// respected). Input that is not a list gives `None`.
#[must_use]
pub fn split_list_elements(snbt: &str) -> Option<Vec<String>> {
    let s = snbt.trim();
    let inner = s.strip_prefix('[')?.strip_suffix(']')?;
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0_i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in inner.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c);
            }
            '[' | '{' | '(' => {
                depth += 1;
                cur.push(c);
            }
            ']' | '}' | ')' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
                cur.push(c);
            }
            ',' if depth == 0 => {
                out.push(cur.trim().to_owned());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if quote.is_some() || depth != 0 {
        return None;
    }
    if !cur.trim().is_empty() || !out.is_empty() {
        out.push(cur.trim().to_owned());
    }
    out.retain(|e| !e.is_empty());
    Some(out)
}

/// Whether a lore element is the marker's own line (`Veinminer` + level text).
#[must_use]
pub fn is_marker_element(element: &str) -> bool {
    let mut rest = element;
    while let Some(i) = rest.find(LORE_PREFIX) {
        let after = &rest[i + LORE_PREFIX.len()..];
        let word: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let numeral = !word.is_empty()
            && (word.bytes().all(|b| b.is_ascii_digit())
                || word.bytes().all(|b| matches!(b, b'I' | b'V' | b'X')));
        if numeral {
            return true;
        }
        rest = after;
    }
    false
}

fn join_list(elements: &[String]) -> String {
    format!("[{}]", elements.join(","))
}

/// The lore SNBT list after setting the marker line: other lines are kept, an old marker line is
/// replaced, the new one is appended. `existing` is the current `lore` component (`None` or
/// unparsable: none), `new_element` the SNBT of the new line.
#[must_use]
pub fn merge_lore(existing: Option<&str>, new_element: &str) -> String {
    let mut elements = existing.and_then(split_list_elements).unwrap_or_default();
    elements.retain(|e| !is_marker_element(e));
    elements.push(new_element.to_owned());
    join_list(&elements)
}

/// The lore SNBT list without the marker line; `None` when nothing is left (remove the
/// component).
#[must_use]
pub fn strip_lore(existing: &str) -> Option<String> {
    let mut elements = split_list_elements(existing)?;
    elements.retain(|e| !is_marker_element(e));
    if elements.is_empty() {
        None
    } else {
        Some(join_list(&elements))
    }
}

// ---------------------------------------------------------------------------------------------
// SDK part
// ---------------------------------------------------------------------------------------------

/// The marker level of a stack (0 = none or unreadable).
#[must_use]
pub fn read_marker(stack: &ItemStack) -> u32 {
    stack
        .get_data::<i32>(MARKER_KEY)
        .ok()
        .flatten()
        .map_or(0, level_from_stored)
}

/// The lore element (SNBT) of the marker line for `level`, as the SDK writes text.
fn lore_element(level: u32) -> Option<String> {
    let meta = ItemMeta::new().lore([Text::plain(lore_line(level))]);
    let (_, list) = meta
        .components()
        .into_iter()
        .find(|(name, _)| name.ends_with("lore"))?;
    split_list_elements(&list)?.into_iter().next()
}

/// Writes the marker (`level` clamped to `1..=max_level`) and the lore line onto `stack`.
/// Returns the level written.
///
/// # Errors
/// The SDK's error when the stack refuses the data or the component.
pub fn write_marker(stack: &ItemStack, level: u32, max_level: u32) -> Result<u32> {
    let level = clamp_level(level, max_level);
    stack.put_data(MARKER_KEY, i32::try_from(level).unwrap_or(i32::MAX))?;
    if let Some(element) = lore_element(level) {
        let existing = stack.component("minecraft:lore").ok();
        stack.set_component("minecraft:lore", &merge_lore(existing.as_deref(), &element))?;
    }
    Ok(level)
}

/// Removes the marker and its lore line from `stack`.
///
/// # Errors
/// The SDK's error when the stack refuses the change.
pub fn remove_marker(stack: &ItemStack) -> Result<()> {
    stack.remove_data(MARKER_KEY)?;
    if let Ok(existing) = stack.component("minecraft:lore") {
        match strip_lore(&existing) {
            Some(list) => stack.set_component("minecraft:lore", &list)?,
            None if split_list_elements(&existing).is_some() => {
                stack.set_component("minecraft:lore", "")?;
            }
            None => {}
        }
    }
    Ok(())
}

const MAIN_HAND: &str = "weapon.mainhand";

/// Marks the main-hand item of `player` (on the player's owner). Returns the level written;
/// errors when the hand is empty.
///
/// # Errors
/// The SDK's error, or `InvalidArgument` for an empty hand.
pub fn mark_held(ctx: &Ctx<'_>, player: Uuid, level: u32, max_level: u32) -> Result<u32> {
    let p = ctx.player(player);
    let stack = p.slot(MAIN_HAND)?;
    if stack.is_empty() {
        return Err(Error::new(
            soulshale_plugin::ErrorCode::InvalidArgument,
            "the main hand is empty",
        ));
    }
    let written = write_marker(&stack, level, max_level)?;
    p.set_slot(MAIN_HAND, &stack)?;
    Ok(written)
}

/// Removes the marker from the main-hand item of `player`.
///
/// # Errors
/// The SDK's error.
pub fn unmark_held(ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
    let p = ctx.player(player);
    let stack = p.slot(MAIN_HAND)?;
    if stack.is_empty() {
        return Ok(());
    }
    remove_marker(&stack)?;
    p.set_slot(MAIN_HAND, &stack)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_zero_disables_check() {
        assert!(passes(0, 0, 3));
        assert!(passes(2, 0, 3));
        assert!(passes(0, 0, 0));
    }

    #[test]
    fn min_requires_level() {
        assert!(!passes(0, 1, 3));
        assert!(passes(1, 1, 3));
        assert!(passes(3, 2, 3));
        assert!(!passes(1, 2, 3));
        assert!(passes(5, 2, 3)); // lowered max keeps old items working
    }

    #[test]
    fn clamp_into_range() {
        assert_eq!(clamp_level(0, 3), 1);
        assert_eq!(clamp_level(2, 3), 2);
        assert_eq!(clamp_level(9, 3), 3);
        assert_eq!(clamp_level(5, 0), 1);
        assert_eq!(clamp_level(u32::MAX, u32::MAX), u32::MAX);
    }

    #[test]
    fn clamp_property() {
        let mut x = 12345_u64;
        for _ in 0..500 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let level = (x % 50) as u32;
            let max = ((x >> 8) % 20) as u32;
            let c = clamp_level(level, max);
            assert!(c >= 1 && c <= max.max(1));
        }
    }

    #[test]
    fn roman_numerals_up_to_ten() {
        let want = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
        for (i, w) in want.iter().enumerate() {
            assert_eq!(roman(i as u32 + 1), Some(*w));
        }
        assert_eq!(roman(0), None);
        assert_eq!(roman(11), None);
    }

    #[test]
    fn lore_text() {
        assert_eq!(lore_line(1), "Veinminer I");
        assert_eq!(lore_line(2), "Veinminer II");
        assert_eq!(lore_line(10), "Veinminer X");
        assert_eq!(lore_line(11), "Veinminer 11");
        assert_eq!(lore_line(0), "Veinminer 0");
    }

    #[test]
    fn level_of_reads_tool() {
        let t = Tool {
            marker_level: 4,
            ..Tool::default()
        };
        assert_eq!(level_of(&t), 4);
        assert_eq!(level_of(&Tool::default()), 0);
    }

    #[test]
    fn stored_levels() {
        assert_eq!(level_from_stored(3), 3);
        assert_eq!(level_from_stored(0), 0);
        assert_eq!(level_from_stored(-5), 0);
    }

    #[test]
    fn split_plain_list() {
        assert_eq!(split_list_elements("[]").unwrap(), Vec::<String>::new());
        assert_eq!(split_list_elements(" [ ] ").unwrap(), Vec::<String>::new());
        assert_eq!(
            split_list_elements("[a,b, c]").unwrap(),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn split_respects_quotes_and_nesting() {
        let l = r#"[{text:"a,b",extra:[{text:"x"},{text:"y"}]},'it\'s, ok',"q\",r"]"#;
        let parts = split_list_elements(l).unwrap();
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert!(parts[0].starts_with("{text:\"a,b\""));
        assert_eq!(parts[1], r"'it\'s, ok'");
        assert_eq!(parts[2], r#""q\",r""#);
    }

    #[test]
    fn split_rejects_garbage() {
        assert!(split_list_elements("").is_none());
        assert!(split_list_elements("abc").is_none());
        assert!(split_list_elements("[a").is_none());
        assert!(split_list_elements("[{a]").is_none());
        assert!(split_list_elements("[\"a]").is_none());
        assert!(split_list_elements("[a}]").is_none());
    }

    #[test]
    fn marker_element_detection() {
        assert!(is_marker_element(r#"{"text":"Veinminer II"}"#));
        assert!(is_marker_element(r#"{text:"Veinminer 12",italic:0b}"#));
        assert!(is_marker_element("'Veinminer X'"));
        assert!(!is_marker_element(r#"{"text":"Veinminer rocks"}"#));
        assert!(!is_marker_element(r#"{"text":"Veinminer "}"#));
        assert!(!is_marker_element(r#"{"text":"Sharpness II"}"#));
        assert!(!is_marker_element(""));
    }

    #[test]
    fn merge_into_nothing() {
        assert_eq!(merge_lore(None, "'A'"), "['A']");
        assert_eq!(merge_lore(Some("[]"), "'A'"), "['A']");
        assert_eq!(merge_lore(Some("garbage"), "'A'"), "['A']");
    }

    #[test]
    fn merge_keeps_other_lines_and_replaces_old_marker() {
        let existing = r#"['{"text":"Forged"}','{"text":"Veinminer I"}']"#;
        let new = r#"'{"text":"Veinminer III"}'"#;
        let out = merge_lore(Some(existing), new);
        assert_eq!(out, format!(r#"['{{"text":"Forged"}}',{new}]"#));
        // idempotent
        assert_eq!(merge_lore(Some(&out), new), out);
    }

    #[test]
    fn merge_never_duplicates_marker() {
        let new = "'Veinminer II'";
        let mut lore = String::new();
        for level_text in ["'Veinminer I'", new, "'Veinminer X'", new] {
            lore = merge_lore(Some(&lore), level_text);
            assert_eq!(split_list_elements(&lore).unwrap().len(), 1);
        }
    }

    #[test]
    fn strip_removes_only_marker() {
        let existing = r#"['{"text":"Forged"}','{"text":"Veinminer I"}']"#;
        assert_eq!(strip_lore(existing).unwrap(), r#"['{"text":"Forged"}']"#);
        assert_eq!(strip_lore("['Veinminer II']"), None);
        assert_eq!(strip_lore("[]"), None);
        assert_eq!(strip_lore("not a list"), None);
        assert_eq!(strip_lore("['a']").unwrap(), "['a']");
    }

    #[test]
    fn merge_strip_roundtrip_property() {
        let mut x = 777_u64;
        for _ in 0..200 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let n = (x % 4) as usize;
            let others: Vec<String> = (0..n).map(|i| format!("'line {i}, x'")).collect();
            let base = format!("[{}]", others.join(","));
            let level = (x >> 5) % 12 + 1;
            let element = format!("'{}'", lore_line(level as u32));
            let merged = merge_lore(Some(&base), &element);
            let stripped = strip_lore(&merged);
            if others.is_empty() {
                assert_eq!(stripped, None);
            } else {
                assert_eq!(stripped.unwrap(), base);
            }
        }
    }
}
