// SPDX-License-Identifier: AGPL-3.0-only
//! Lightweight Unicode bidirectional analysis for text layout.
//!
//! This implements the parts of UAX #9 needed by the renderer: paragraph
//! direction detection, explicit embeddings/overrides, weak number handling,
//! neutral resolution and level-based visual reordering (rule L2). It uses the
//! Unicode property tables already bundled with `swash` so no additional crate
//! is required.

use swash::text::{BidiClass, Codepoint};

/// A logical byte range of text at one embedding level, in visual order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BidiRun {
    pub start: usize,
    pub end: usize,
    pub rtl: bool,
    pub level: u8,
}

#[derive(Clone, Copy)]
struct CharInfo {
    start: usize,
    end: usize,
    ch: char,
    class: BidiClass,
    original: BidiClass,
    level: u8,
}

/// Direction used to resolve neutrals: numbers behave like RTL strong types.
fn strong_dir(class: BidiClass) -> Option<BidiClass> {
    match class {
        BidiClass::L => Some(BidiClass::L),
        BidiClass::R | BidiClass::AL | BidiClass::EN | BidiClass::AN => Some(BidiClass::R),
        _ => None,
    }
}

fn next_odd(level: u8) -> u8 {
    if level % 2 == 0 {
        level.saturating_add(1)
    } else {
        level
    }
}

fn next_even(level: u8) -> u8 {
    if level % 2 == 1 {
        level.saturating_add(1)
    } else {
        level
    }
}

#[derive(Clone, Copy)]
struct Embedding {
    level: u8,
    override_class: Option<BidiClass>,
    isolate: bool,
}

/// Unicode Bidi_Paired_Bracket pairs (opening, closing). Covers the ASCII
/// brackets plus the common BMP bracket blocks used by RTL scripts.
fn bracket_pair(ch: char) -> Option<(char, bool)> {
    const PAIRS: &[(char, char)] = &[
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('\u{0F3A}', '\u{0F3B}'),
        ('\u{0F3C}', '\u{0F3D}'),
        ('\u{169B}', '\u{169C}'),
        ('\u{2045}', '\u{2046}'),
        ('\u{207D}', '\u{207E}'),
        ('\u{208D}', '\u{208E}'),
        ('\u{2308}', '\u{2309}'),
        ('\u{230A}', '\u{230B}'),
        ('\u{2329}', '\u{232A}'),
        ('\u{2768}', '\u{2769}'),
        ('\u{276A}', '\u{276B}'),
        ('\u{276C}', '\u{276D}'),
        ('\u{276E}', '\u{276F}'),
        ('\u{2770}', '\u{2771}'),
        ('\u{2772}', '\u{2773}'),
        ('\u{2774}', '\u{2775}'),
        ('\u{27C5}', '\u{27C6}'),
        ('\u{27E6}', '\u{27E7}'),
        ('\u{27E8}', '\u{27E9}'),
        ('\u{27EA}', '\u{27EB}'),
        ('\u{27EC}', '\u{27ED}'),
        ('\u{27EE}', '\u{27EF}'),
        ('\u{2983}', '\u{2984}'),
        ('\u{2985}', '\u{2986}'),
        ('\u{2987}', '\u{2988}'),
        ('\u{2989}', '\u{298A}'),
        ('\u{298B}', '\u{298C}'),
        ('\u{298D}', '\u{298E}'),
        ('\u{298F}', '\u{2990}'),
        ('\u{2991}', '\u{2992}'),
        ('\u{2993}', '\u{2994}'),
        ('\u{2995}', '\u{2996}'),
        ('\u{2997}', '\u{2998}'),
        ('\u{29D8}', '\u{29D9}'),
        ('\u{29DA}', '\u{29DB}'),
        ('\u{29FC}', '\u{29FD}'),
        ('\u{2E22}', '\u{2E23}'),
        ('\u{2E24}', '\u{2E25}'),
        ('\u{2E26}', '\u{2E27}'),
        ('\u{2E28}', '\u{2E29}'),
        ('\u{3008}', '\u{3009}'),
        ('\u{300A}', '\u{300B}'),
        ('\u{300C}', '\u{300D}'),
        ('\u{300E}', '\u{300F}'),
        ('\u{3010}', '\u{3011}'),
        ('\u{3014}', '\u{3015}'),
        ('\u{3016}', '\u{3017}'),
        ('\u{3018}', '\u{3019}'),
        ('\u{301A}', '\u{301B}'),
        ('\u{FE59}', '\u{FE5A}'),
        ('\u{FE5B}', '\u{FE5C}'),
        ('\u{FE5D}', '\u{FE5E}'),
        ('\u{FF08}', '\u{FF09}'),
        ('\u{FF3B}', '\u{FF3D}'),
        ('\u{FF5B}', '\u{FF5D}'),
        ('\u{FF5F}', '\u{FF60}'),
        ('\u{FF62}', '\u{FF63}'),
    ];
    for &(open, close) in PAIRS {
        if ch == open {
            return Some((close, true));
        }
        if ch == close {
            return Some((open, false));
        }
    }
    None
}

/// Resolves FSI isolates by scanning forward to their matching PDI and
/// returning whether the enclosed text starts with an RTL strong character.
fn fsi_is_rtl(infos: &[CharInfo], start: usize) -> bool {
    let mut depth = 0usize;
    for info in &infos[start + 1..] {
        match info.original {
            BidiClass::LRI | BidiClass::RLI | BidiClass::FSI => depth += 1,
            BidiClass::PDI => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            BidiClass::L if depth == 0 => return false,
            BidiClass::R | BidiClass::AL if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Returns the visual runs for a single paragraph (no newlines).
pub(crate) fn visual_runs(text: &str) -> Vec<BidiRun> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut infos: Vec<CharInfo> = text
        .char_indices()
        .map(|(start, ch)| {
            let class = ch.bidi_class();
            CharInfo {
                start,
                end: start + ch.len_utf8(),
                ch,
                class,
                original: class,
                level: 0,
            }
        })
        .collect();
    if infos.is_empty() {
        return Vec::new();
    }

    // P2/P3: determine paragraph base direction from the first strong char.
    let mut base_level = 0u8;
    for info in &infos {
        match info.original {
            BidiClass::L => {
                base_level = 0;
                break;
            }
            BidiClass::R | BidiClass::AL => {
                base_level = 1;
                break;
            }
            _ => {}
        }
    }

    // X1-X9: explicit embeddings, overrides and isolates. Isolate
    // initiators push an isolate entry; PDI pops back to the matching
    // isolate (ignoring any embeddings still open inside it).
    let mut stack = vec![Embedding {
        level: base_level,
        override_class: None,
        isolate: false,
    }];
    for idx in 0..infos.len() {
        let original = infos[idx].original;
        let top = *stack.last().unwrap();
        infos[idx].level = top.level;
        match original {
            BidiClass::RLE | BidiClass::RLI => {
                if stack.len() < 125 {
                    let next = next_odd(top.level);
                    stack.push(Embedding {
                        level: next,
                        override_class: None,
                        isolate: original == BidiClass::RLI,
                    });
                }
                infos[idx].class = if original == BidiClass::RLI {
                    BidiClass::ON
                } else {
                    BidiClass::BN
                };
            }
            BidiClass::LRE | BidiClass::LRI => {
                if stack.len() < 125 {
                    let next = next_even(top.level);
                    stack.push(Embedding {
                        level: next,
                        override_class: None,
                        isolate: original == BidiClass::LRI,
                    });
                }
                infos[idx].class = if original == BidiClass::LRI {
                    BidiClass::ON
                } else {
                    BidiClass::BN
                };
            }
            BidiClass::FSI => {
                let rtl = fsi_is_rtl(&infos, idx);
                if stack.len() < 125 {
                    let next = if rtl {
                        next_odd(top.level)
                    } else {
                        next_even(top.level)
                    };
                    stack.push(Embedding {
                        level: next,
                        override_class: None,
                        isolate: true,
                    });
                }
                infos[idx].class = BidiClass::ON;
            }
            BidiClass::RLO => {
                if stack.len() < 125 {
                    let next = next_odd(top.level);
                    stack.push(Embedding {
                        level: next,
                        override_class: Some(BidiClass::R),
                        isolate: false,
                    });
                }
                infos[idx].class = BidiClass::BN;
            }
            BidiClass::LRO => {
                if stack.len() < 125 {
                    let next = next_even(top.level);
                    stack.push(Embedding {
                        level: next,
                        override_class: Some(BidiClass::L),
                        isolate: false,
                    });
                }
                infos[idx].class = BidiClass::BN;
            }
            BidiClass::PDF => {
                if stack.len() > 1 && !stack.last().unwrap().isolate {
                    stack.pop();
                }
                infos[idx].level = stack.last().unwrap().level;
                infos[idx].class = BidiClass::BN;
            }
            BidiClass::PDI => {
                if stack.len() > 1 {
                    while stack.len() > 1 {
                        let entry = stack.pop().unwrap();
                        if entry.isolate {
                            break;
                        }
                    }
                }
                infos[idx].level = stack.last().unwrap().level;
                infos[idx].class = BidiClass::ON;
            }
            _ => {
                if let Some(over) = top.override_class {
                    infos[idx].class = over;
                }
            }
        }
    }

    // W1: NSM inherits the previous character's type.
    let mut prev_class = if base_level == 1 {
        BidiClass::R
    } else {
        BidiClass::L
    };
    for info in &mut infos {
        if info.class == BidiClass::NSM {
            info.class = prev_class;
        }
        if info.class != BidiClass::BN {
            prev_class = info.class;
        }
    }

    // W2/W3/W7: AL -> R, EN after AL -> AN, EN after L -> L.
    let mut last_strong = if base_level == 1 {
        BidiClass::R
    } else {
        BidiClass::L
    };
    for info in &mut infos {
        match info.class {
            BidiClass::AL => {
                info.class = BidiClass::R;
                last_strong = BidiClass::AL;
            }
            BidiClass::R => {
                last_strong = BidiClass::R;
            }
            BidiClass::L => {
                last_strong = BidiClass::L;
            }
            BidiClass::EN => {
                if last_strong == BidiClass::AL {
                    info.class = BidiClass::AN;
                } else if last_strong == BidiClass::L {
                    info.class = BidiClass::L;
                    last_strong = BidiClass::L;
                }
            }
            _ => {}
        }
    }

    // W4/W5/W6: separators/terminators between numbers keep numeric direction.
    let n = infos.len();
    for i in 0..n {
        let class = infos[i].class;
        if matches!(class, BidiClass::ES | BidiClass::CS) {
            let prev = if i > 0 { infos[i - 1].class } else { BidiClass::BN };
            let next = if i + 1 < n { infos[i + 1].class } else { BidiClass::BN };
            if prev == BidiClass::EN && next == BidiClass::EN {
                infos[i].class = BidiClass::EN;
            } else if prev == BidiClass::AN && next == BidiClass::AN {
                infos[i].class = BidiClass::AN;
            }
        } else if class == BidiClass::ET {
            let prev = if i > 0 { infos[i - 1].class } else { BidiClass::BN };
            let next = if i + 1 < n { infos[i + 1].class } else { BidiClass::BN };
            if matches!(prev, BidiClass::EN | BidiClass::AN)
                || matches!(next, BidiClass::EN | BidiClass::AN)
            {
                infos[i].class = if prev == BidiClass::AN || next == BidiClass::AN {
                    BidiClass::AN
                } else {
                    BidiClass::EN
                };
            }
        }
    }

    // N0: resolve paired brackets using the enclosed strong types and the
    // preceding strong context.
    {
        let mut open_stack: Vec<(usize, char)> = Vec::new();
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for idx in 0..n {
            if infos[idx].class != BidiClass::ON {
                continue;
            }
            let Some((_pair, is_open)) = bracket_pair(infos[idx].ch) else {
                continue;
            };
            if is_open {
                if open_stack.len() < 63 {
                    open_stack.push((idx, infos[idx].ch));
                }
            } else if let Some(pos) = open_stack
                .iter()
                .rposition(|&(open_idx, open_ch)| {
                    open_idx < idx
                        && infos[open_idx].level == infos[idx].level
                        && bracket_pair(open_ch).is_some_and(|(close, open)| open && close == infos[idx].ch)
                })
            {
                let (open_idx, _) = open_stack[pos];
                open_stack.truncate(pos);
                pairs.push((open_idx, idx));
            }
        }
        for &(open_idx, close_idx) in &pairs {
            let level = infos[open_idx].level;
            let embedding = if level % 2 == 1 {
                BidiClass::R
            } else {
                BidiClass::L
            };
            let opposite = if embedding == BidiClass::R {
                BidiClass::L
            } else {
                BidiClass::R
            };
            let mut found_embedding = false;
            let mut found_opposite = false;
            for info in &infos[open_idx + 1..close_idx] {
                match strong_dir(info.class) {
                    Some(dir) if dir == embedding => found_embedding = true,
                    Some(_) => found_opposite = true,
                    None => {}
                }
            }
            let resolved = if found_embedding {
                Some(embedding)
            } else if found_opposite {
                let prev = infos[..open_idx]
                    .iter()
                    .rev()
                    .find_map(|info| strong_dir(info.class));
                if prev == Some(opposite) {
                    Some(opposite)
                } else {
                    Some(embedding)
                }
            } else {
                None
            };
            if let Some(dir) = resolved {
                infos[open_idx].class = dir;
                infos[close_idx].class = dir;
            }
        }
    }

    // N1/N2: resolve neutral runs using surrounding strong directions.
    let mut i = 0;
    while i < n {
        let class = infos[i].class;
        let is_neutral = matches!(
            class,
            BidiClass::ON
                | BidiClass::WS
                | BidiClass::S
                | BidiClass::B
                | BidiClass::ES
                | BidiClass::ET
                | BidiClass::CS
                | BidiClass::FSI
                | BidiClass::LRI
                | BidiClass::RLI
                | BidiClass::PDI
        );
        if !is_neutral {
            i += 1;
            continue;
        }
        let start = i;
        let run_level = infos[start].level;
        while i < n {
            let c = infos[i].class;
            if infos[i].level == run_level
                && matches!(
                    c,
                    BidiClass::ON
                        | BidiClass::WS
                        | BidiClass::S
                        | BidiClass::B
                        | BidiClass::ES
                        | BidiClass::ET
                        | BidiClass::CS
                        | BidiClass::FSI
                        | BidiClass::LRI
                        | BidiClass::RLI
                        | BidiClass::PDI
                )
            {
                i += 1;
            } else {
                break;
            }
        }
        let prev = if start > 0 {
            strong_dir(infos[start - 1].class)
        } else {
            None
        };
        let next = if i < n { strong_dir(infos[i].class) } else { None };
        let embed_dir = if infos[start].level % 2 == 1 {
            BidiClass::R
        } else {
            BidiClass::L
        };
        let resolved = if let Some(p) = prev {
            if let Some(q) = next {
                if p == q {
                    p
                } else {
                    embed_dir
                }
            } else {
                embed_dir
            }
        } else if let Some(q) = next {
            if q == embed_dir {
                q
            } else {
                embed_dir
            }
        } else {
            embed_dir
        };
        for info in &mut infos[start..i] {
            info.class = resolved;
        }
    }

    // I1/I2: resolve implicit levels.
    for info in &mut infos {
        let embed = info.level;
        let resolved = match info.class {
            BidiClass::L => {
                if embed % 2 == 1 {
                    embed.saturating_add(1)
                } else {
                    embed
                }
            }
            BidiClass::R => {
                if embed % 2 == 0 {
                    embed.saturating_add(1)
                } else {
                    embed
                }
            }
            BidiClass::EN => {
                if embed % 2 == 1 {
                    embed.saturating_add(1)
                } else {
                    embed
                }
            }
            BidiClass::AN => {
                if embed % 2 == 1 {
                    embed.saturating_add(1)
                } else {
                    embed.saturating_add(2)
                }
            }
            _ => embed,
        };
        info.level = resolved.min(125);
    }

    // L1: reset whitespace/separators at the end of a line to the paragraph
    // level. Paragraphs never contain newlines here.
    let mut trailing_start = n;
    for idx in (0..n).rev() {
        let cls = infos[idx].original;
        if matches!(
            cls,
            BidiClass::WS | BidiClass::ON | BidiClass::B | BidiClass::S | BidiClass::BN
        ) {
            trailing_start = idx;
        } else {
            break;
        }
    }
    for info in &mut infos[trailing_start..] {
        info.level = base_level;
    }

    // Group consecutive characters of equal level into runs.
    let mut runs: Vec<BidiRun> = Vec::new();
    let mut idx = 0;
    while idx < n {
        let level = infos[idx].level;
        let start = infos[idx].start;
        let mut end = infos[idx].end;
        idx += 1;
        while idx < n && infos[idx].level == level {
            end = infos[idx].end;
            idx += 1;
        }
        runs.push(BidiRun {
            start,
            end,
            rtl: level % 2 == 1,
            level,
        });
    }

    // L2: reverse contiguous sequences of runs at each level from the highest
    // level down to the lowest odd level.
    let max_level = runs.iter().map(|r| r.level).max().unwrap_or(0);
    let lowest_odd = runs
        .iter()
        .map(|r| r.level)
        .filter(|level| level % 2 == 1)
        .min();
    if let Some(lowest_odd) = lowest_odd {
        for level in (lowest_odd..=max_level).rev() {
            let mut start = 0;
            while start < runs.len() {
                if runs[start].level < level {
                    start += 1;
                    continue;
                }
                let mut end = start + 1;
                while end < runs.len() && runs[end].level >= level {
                    end += 1;
                }
                runs[start..end].reverse();
                start = end;
            }
        }
    }
    runs
}

/// Returns the paragraph base direction (`true` = RTL).
pub(crate) fn is_rtl_paragraph(text: &str) -> bool {
    for ch in text.chars() {
        match ch.bidi_class() {
            BidiClass::L => return false,
            BidiClass::R | BidiClass::AL => return true,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visual_text(text: &str) -> Vec<&str> {
        visual_runs(text)
            .into_iter()
            .map(|run| &text[run.start..run.end])
            .collect()
    }

    #[test]
    fn ltr_english_is_one_run() {
        assert_eq!(visual_text("hello"), vec!["hello"]);
        assert!(!is_rtl_paragraph("hello"));
    }

    #[test]
    fn arabic_and_mixed_numbers_reorder_visually() {
        assert!(is_rtl_paragraph("مرحبا"));
        let runs = visual_runs("مرحبا 123");
        assert_eq!(runs.len(), 2);
        assert_eq!(&"مرحبا 123"[runs[0].start..runs[0].end], "123");
        assert_eq!(&"مرحبا 123"[runs[1].start..runs[1].end], "مرحبا ");
        assert!(runs[0].level % 2 == 0);
        assert!(runs[1].level % 2 == 1);
    }

    #[test]
    fn paired_brackets_resolve_under_embedding_direction() {
        assert_eq!(bracket_pair('('), Some((')', true)));
        assert_eq!(bracket_pair(')'), Some(('(', false)));
        assert_eq!(bracket_pair('\u{3008}'), Some(('\u{3009}', true)));
        // N0: preceding strong L and enclosed opposite strong R makes the
        // bracket pair resolve to the embedding direction L, so ')' stays in
        // an LTR run instead of joining the RTL run.
        let text = "b(\u{05D0})\u{05D2}";
        let runs = visual_runs(text);
        assert!(
            runs.iter()
                .any(|r| r.level == 0 && text[r.start..r.end].contains(')')),
            "runs={runs:?}"
        );
    }

    #[test]
    fn isolates_use_matching_pdi_and_fsi_direction() {
        // FSI scans its content: 1 then Hebrew => RTL isolate at level 1,
        // pushing the EN digit to implicit level 2.
        let text = "a\u{2068}1\u{05D0}\u{2069}b";
        let runs = visual_runs(text);
        assert!(
            runs.iter()
                .any(|r| r.level == 2 && &text[r.start..r.end] == "1"),
            "runs={runs:?}"
        );
        // LRI inside an RTL paragraph pushes its Latin content to level 2.
        let text = "\u{05D0}\u{2066}a\u{2069}\u{05D1}";
        let runs = visual_runs(text);
        assert!(
            runs.iter()
                .any(|r| r.level == 2 && &text[r.start..r.end] == "a"),
            "runs={runs:?}"
        );
    }

    #[test]
    fn mixed_ltr_and_rtl_keeps_paragraph_order() {
        let runs = visual_runs("abc مرحبا");
        assert_eq!(runs.len(), 2);
        assert_eq!(&"abc مرحبا"[runs[0].start..runs[0].end], "abc ");
        assert_eq!(&"abc مرحبا"[runs[1].start..runs[1].end], "مرحبا");
        assert!(!runs[0].rtl && runs[1].rtl);
    }
}
