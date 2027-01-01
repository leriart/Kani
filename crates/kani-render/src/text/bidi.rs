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

    // X1-X9: explicit embeddings, overrides and isolates (simplified stack).
    let mut stack = vec![Embedding {
        level: base_level,
        override_class: None,
    }];
    for info in &mut infos {
        let top = *stack.last().unwrap();
        info.level = top.level;
        match info.original {
            BidiClass::RLE | BidiClass::RLI => {
                if stack.len() < 125 {
                    let next = next_odd(top.level);
                    stack.push(Embedding {
                        level: next,
                        override_class: None,
                    });
                }
                info.class = BidiClass::BN;
            }
            BidiClass::LRE | BidiClass::LRI => {
                if stack.len() < 125 {
                    let next = next_even(top.level);
                    stack.push(Embedding {
                        level: next,
                        override_class: None,
                    });
                }
                info.class = BidiClass::BN;
            }
            BidiClass::RLO => {
                if stack.len() < 125 {
                    let next = next_odd(top.level);
                    stack.push(Embedding {
                        level: next,
                        override_class: Some(BidiClass::R),
                    });
                }
                info.class = BidiClass::BN;
            }
            BidiClass::LRO => {
                if stack.len() < 125 {
                    let next = next_even(top.level);
                    stack.push(Embedding {
                        level: next,
                        override_class: Some(BidiClass::L),
                    });
                }
                info.class = BidiClass::BN;
            }
            BidiClass::PDF | BidiClass::PDI => {
                if stack.len() > 1 {
                    stack.pop();
                }
                info.level = stack.last().unwrap().level;
                info.class = BidiClass::BN;
            }
            _ => {
                if let Some(over) = top.override_class {
                    info.class = over;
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
        while i < n {
            let c = infos[i].class;
            if matches!(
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
            ) {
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
    fn mixed_ltr_and_rtl_keeps_paragraph_order() {
        let runs = visual_runs("abc مرحبا");
        assert_eq!(runs.len(), 2);
        assert_eq!(&"abc مرحبا"[runs[0].start..runs[0].end], "abc ");
        assert_eq!(&"abc مرحبا"[runs[1].start..runs[1].end], "مرحبا");
        assert!(!runs[0].rtl && runs[1].rtl);
    }
}
