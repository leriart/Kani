// SPDX-License-Identifier: AGPL-3.0-only
//! Small backtracking regular-expression engine used for JavaScript features
//! that the Rust `regex` crate intentionally rejects: backreferences,
//! lookahead/lookbehind and named backreferences.

#[derive(Clone, Debug)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    /// Capturing groups in index order (`groups[0]` corresponds to group 1).
    pub groups: Vec<Option<(usize, usize)>>,
    pub names: Vec<(String, usize)>,
}

#[derive(Clone, Debug)]
enum ClassItem {
    Char(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Clone, Debug)]
struct CharClass {
    negated: bool,
    items: Vec<ClassItem>,
}

impl CharClass {
    fn matches(&self, ch: char, ignore_case: bool) -> bool {
        let mut hit = false;
        for item in &self.items {
            let matched = match item {
                ClassItem::Char(c) => char_eq(ch, *c, ignore_case),
                ClassItem::Range(a, b) => {
                    let (lc, la, lb) = if ignore_case {
                        (ch.to_ascii_lowercase(), a.to_ascii_lowercase(), b.to_ascii_lowercase())
                    } else {
                        (ch, *a, *b)
                    };
                    lc >= la && lc <= lb
                }
                ClassItem::Digit(pos) => ch.is_ascii_digit() == *pos,
                ClassItem::Word(pos) => is_word_char(ch) == *pos,
                ClassItem::Space(pos) => ch.is_whitespace() == *pos,
            };
            if matched {
                hit = true;
                break;
            }
        }
        hit != self.negated
    }
}

fn char_eq(a: char, b: char, ignore_case: bool) -> bool {
    if ignore_case {
        a.to_lowercase().eq(b.to_lowercase())
    } else {
        a == b
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[derive(Clone, Debug)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(CharClass),
    Start,
    End,
    WordBoundary(bool),
    Group {
        index: usize,
        node: Box<Node>,
    },
    Backref(usize),
    NamedBackref(String),
    Lookahead {
        positive: bool,
        node: Box<Node>,
    },
    Lookbehind {
        positive: bool,
        node: Box<Node>,
    },
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
}

pub struct Regex {
    root: Node,
    group_count: usize,
    named: Vec<(String, usize)>,
    ignore_case: bool,
    multiline: bool,
    dotall: bool,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    group_count: usize,
    named: Vec<(String, usize)>,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_alt(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap())
        } else {
            Ok(Node::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            items.push(self.parse_quantified()?);
        }
        if items.is_empty() {
            Ok(Node::Empty)
        } else if items.len() == 1 {
            Ok(items.pop().unwrap())
        } else {
            Ok(Node::Concat(items))
        }
    }

    fn parse_quantified(&mut self) -> Result<Node, String> {
        let mut node = self.parse_atom()?;
        loop {
            let (min, max) = match self.peek() {
                Some('*') => {
                    self.pos += 1;
                    (0, None)
                }
                Some('+') => {
                    self.pos += 1;
                    (1, None)
                }
                Some('?') => {
                    self.pos += 1;
                    (0, Some(1))
                }
                Some('{') => {
                    let save = self.pos;
                    self.pos += 1;
                    let mut first = String::new();
                    while let Some(c) = self.peek() {
                        if c.is_ascii_digit() {
                            first.push(c);
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    if first.is_empty() {
                        self.pos = save;
                        break;
                    }
                    let min: usize = first.parse().unwrap_or(0);
                    let max = if self.peek() == Some(',') {
                        self.pos += 1;
                        let mut second = String::new();
                        while let Some(c) = self.peek() {
                            if c.is_ascii_digit() {
                                second.push(c);
                                self.pos += 1;
                            } else {
                                break;
                            }
                        }
                        if second.is_empty() {
                            None
                        } else {
                            Some(second.parse().unwrap_or(usize::MAX))
                        }
                    } else {
                        Some(min)
                    };
                    if self.peek() != Some('}') {
                        self.pos = save;
                        break;
                    }
                    self.pos += 1;
                    if let Some(mx) = max {
                        if mx < min {
                            return Err("numbers out of order in {} quantifier".into());
                        }
                    }
                    (min, max)
                }
                _ => break,
            };
            let greedy = if self.peek() == Some('?') {
                self.pos += 1;
                false
            } else {
                true
            };
            node = Node::Repeat {
                node: Box::new(node),
                min,
                max,
                greedy,
            };
        }
        Ok(node)
    }

    fn parse_atom(&mut self) -> Result<Node, String> {
        let Some(ch) = self.next() else {
            return Ok(Node::Empty);
        };
        match ch {
            '.' => Ok(Node::Any),
            '^' => Ok(Node::Start),
            '$' => Ok(Node::End),
            '(' => {
                if self.peek() == Some('?') {
                    self.pos += 1;
                    match self.peek() {
                        Some(':') => {
                            self.pos += 1;
                            let inner = self.parse_alt()?;
                            if self.next() != Some(')') {
                                return Err("unterminated group".into());
                            }
                            return Ok(inner);
                        }
                        Some('=') | Some('!') => {
                            let positive = self.peek() == Some('=');
                            self.pos += 1;
                            let inner = self.parse_alt()?;
                            if self.next() != Some(')') {
                                return Err("unterminated lookahead".into());
                            }
                            return Ok(Node::Lookahead {
                                positive,
                                node: Box::new(inner),
                            });
                        }
                        Some('<') => {
                            self.pos += 1;
                            match self.peek() {
                                Some('=') | Some('!') => {
                                    let positive = self.peek() == Some('=');
                                    self.pos += 1;
                                    let inner = self.parse_alt()?;
                                    if self.next() != Some(')') {
                                        return Err("unterminated lookbehind".into());
                                    }
                                    return Ok(Node::Lookbehind {
                                        positive,
                                        node: Box::new(inner),
                                    });
                                }
                                _ => {
                                    let mut name = String::new();
                                    while let Some(c) = self.peek() {
                                        if c == '>' {
                                            self.pos += 1;
                                            break;
                                        }
                                        name.push(c);
                                        self.pos += 1;
                                    }
                                    if name.is_empty() {
                                        return Err("invalid named group".into());
                                    }
                                    self.group_count += 1;
                                    let index = self.group_count;
                                    self.named.push((name, index));
                                    let inner = self.parse_alt()?;
                                    if self.next() != Some(')') {
                                        return Err("unterminated named group".into());
                                    }
                                    return Ok(Node::Group {
                                        index,
                                        node: Box::new(inner),
                                    });
                                }
                            }
                        }
                        _ => {
                            // Inline flags such as (?i) are accepted and ignored
                            // (flags come from the regex literal/constructor).
                            if let Some(c) = self.peek() {
                                if c.is_ascii_alphabetic() {
                                    while let Some(c) = self.peek() {
                                        if c == ')' {
                                            self.pos += 1;
                                            return Ok(Node::Empty);
                                        }
                                        if c.is_ascii_alphabetic() || c == '-' {
                                            self.pos += 1;
                                        } else {
                                            return Err("unsupported group modifier".into());
                                        }
                                    }
                                }
                            }
                            return Err("unsupported group syntax".into());
                        }
                    }
                }
                self.group_count += 1;
                let index = self.group_count;
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err("unterminated group".into());
                }
                Ok(Node::Group {
                    index,
                    node: Box::new(inner),
                })
            }
            '[' => self.parse_class(),
            '\\' => self.parse_escape(),
            ')' => Err("unmatched )".into()),
            '*' | '+' | '?' => Err("nothing to repeat".into()),
            other => Ok(Node::Char(other)),
        }
    }

    fn parse_escape(&mut self) -> Result<Node, String> {
        let Some(esc) = self.next() else {
            return Err("trailing backslash".into());
        };
        match esc {
            'd' => Ok(Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Digit(true)],
            })),
            'D' => Ok(Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Digit(false)],
            })),
            'w' => Ok(Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Word(true)],
            })),
            'W' => Ok(Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Word(false)],
            })),
            's' => Ok(Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Space(true)],
            })),
            'S' => Ok(Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Space(false)],
            })),
            'b' => Ok(Node::WordBoundary(true)),
            'B' => Ok(Node::WordBoundary(false)),
            'n' => Ok(Node::Char('\n')),
            'r' => Ok(Node::Char('\r')),
            't' => Ok(Node::Char('\t')),
            'f' => Ok(Node::Char('\u{000c}')),
            'v' => Ok(Node::Char('\u{000b}')),
            '0' => Ok(Node::Char('\0')),
            '1'..='9' => {
                let mut num = esc.to_digit(10).unwrap() as usize;
                while let Some(c) = self.peek() {
                    if c.is_ascii_digit() && num * 10 + (c as usize - '0' as usize) <= self.group_count.max(9) {
                        num = num * 10 + c.to_digit(10).unwrap() as usize;
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                Ok(Node::Backref(num))
            }
            'k' => {
                if self.peek() == Some('<') {
                    self.pos += 1;
                    let mut name = String::new();
                    while let Some(c) = self.peek() {
                        if c == '>' {
                            self.pos += 1;
                            break;
                        }
                        name.push(c);
                        self.pos += 1;
                    }
                    Ok(Node::NamedBackref(name))
                } else {
                    Err("invalid named backreference".into())
                }
            }
            'x' => {
                let mut hex = String::new();
                for _ in 0..2 {
                    if let Some(c) = self.next() {
                        hex.push(c);
                    }
                }
                let code = u32::from_str_radix(&hex, 16).unwrap_or(0);
                Ok(Node::Char(char::from_u32(code).unwrap_or('\u{fffd}')))
            }
            'u' => {
                if self.peek() == Some('{') {
                    self.pos += 1;
                    let mut hex = String::new();
                    while let Some(c) = self.peek() {
                        if c == '}' {
                            self.pos += 1;
                            break;
                        }
                        hex.push(c);
                        self.pos += 1;
                    }
                    let code = u32::from_str_radix(&hex, 16).unwrap_or(0);
                    Ok(Node::Char(char::from_u32(code).unwrap_or('\u{fffd}')))
                } else {
                    let mut hex = String::new();
                    for _ in 0..4 {
                        if let Some(c) = self.next() {
                            hex.push(c);
                        }
                    }
                    let code = u32::from_str_radix(&hex, 16).unwrap_or(0);
                    Ok(Node::Char(char::from_u32(code).unwrap_or('\u{fffd}')))
                }
            }
            other => Ok(Node::Char(other)),
        }
    }

    fn parse_class(&mut self) -> Result<Node, String> {
        let mut negated = false;
        if self.peek() == Some('^') {
            negated = true;
            self.pos += 1;
        }
        let mut items = Vec::new();
        let mut first = true;
        while let Some(ch) = self.next() {
            if ch == ']' && !first {
                return Ok(Node::Class(CharClass { negated, items }));
            }
            first = false;
            let item_start = if ch == '\\' {
                match self.next() {
                    Some('d') => {
                        items.push(ClassItem::Digit(true));
                        continue;
                    }
                    Some('D') => {
                        items.push(ClassItem::Digit(false));
                        continue;
                    }
                    Some('w') => {
                        items.push(ClassItem::Word(true));
                        continue;
                    }
                    Some('W') => {
                        items.push(ClassItem::Word(false));
                        continue;
                    }
                    Some('s') => {
                        items.push(ClassItem::Space(true));
                        continue;
                    }
                    Some('S') => {
                        items.push(ClassItem::Space(false));
                        continue;
                    }
                    Some('n') => '\n',
                    Some('r') => '\r',
                    Some('t') => '\t',
                    Some('f') => '\u{000c}',
                    Some('v') => '\u{000b}',
                    Some('b') => '\u{0008}',
                    Some('0') => '\0',
                    Some('x') => {
                        let mut hex = String::new();
                        for _ in 0..2 {
                            if let Some(c) = self.next() {
                                hex.push(c);
                            }
                        }
                        char::from_u32(u32::from_str_radix(&hex, 16).unwrap_or(0))
                            .unwrap_or('\u{fffd}')
                    }
                    Some('u') => {
                        let mut hex = String::new();
                        if self.peek() == Some('{') {
                            self.pos += 1;
                            while let Some(c) = self.next() {
                                if c == '}' {
                                    break;
                                }
                                hex.push(c);
                            }
                        } else {
                            for _ in 0..4 {
                                if let Some(c) = self.next() {
                                    hex.push(c);
                                }
                            }
                        }
                        char::from_u32(u32::from_str_radix(&hex, 16).unwrap_or(0))
                            .unwrap_or('\u{fffd}')
                    }
                    Some(other) => other,
                    None => return Err("unterminated character class".into()),
                }
            } else {
                ch
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1) != Some(&']') {
                self.pos += 1;
                let end = match self.next() {
                    Some('\\') => match self.next() {
                        Some('n') => '\n',
                        Some('r') => '\r',
                        Some('t') => '\t',
                        Some(c) => c,
                        None => return Err("unterminated character class".into()),
                    },
                    Some(c) => c,
                    None => return Err("unterminated character class".into()),
                };
                items.push(ClassItem::Range(item_start, end));
            } else {
                items.push(ClassItem::Char(item_start));
            }
        }
        Err("unterminated character class".into())
    }
}

type Groups = Vec<Option<(usize, usize)>>;

impl Regex {
    pub fn new(
        pattern: &str,
        ignore_case: bool,
        multiline: bool,
        dotall: bool,
    ) -> Result<Self, String> {
        let chars: Vec<char> = pattern.chars().collect();
        let mut parser = Parser {
            chars,
            pos: 0,
            group_count: 0,
            named: Vec::new(),
        };
        let root = parser.parse_alt()?;
        if parser.pos < parser.chars.len() {
            return Err("unexpected trailing regex characters".into());
        }
        Ok(Self {
            root,
            group_count: parser.group_count,
            named: parser.named,
            ignore_case,
            multiline,
            dotall,
        })
    }

    pub fn find(&self, chars: &[char], start: usize, sticky: bool) -> Option<Match> {
        if start > chars.len() {
            return None;
        }
        let starts: Box<dyn Iterator<Item = usize>> = if sticky {
            Box::new(std::iter::once(start))
        } else {
            Box::new(start..=chars.len())
        };
        for pos in starts {
            let groups = vec![None; self.group_count + 1];
            let mut budget = 200_000usize;
            if let Some((end, groups)) =
                self.eval(&self.root, chars, pos, groups, &mut budget).into_iter().next()
            {
                let mut out_groups = Vec::with_capacity(self.group_count);
                for g in groups.into_iter().skip(1) {
                    out_groups.push(g);
                }
                return Some(Match {
                    start: pos,
                    end,
                    groups: out_groups,
                    names: self.named.clone(),
                });
            }
        }
        None
    }

    fn eval(
        &self,
        node: &Node,
        chars: &[char],
        pos: usize,
        groups: Groups,
        budget: &mut usize,
    ) -> Vec<(usize, Groups)> {
        if *budget == 0 {
            return Vec::new();
        }
        *budget -= 1;
        match node {
            Node::Empty => vec![(pos, groups)],
            Node::Char(c) => {
                if let Some(ch) = chars.get(pos).copied() {
                    if char_eq(ch, *c, self.ignore_case) {
                        return vec![(pos + 1, groups)];
                    }
                }
                Vec::new()
            }
            Node::Any => {
                if let Some(ch) = chars.get(pos).copied() {
                    if self.dotall || ch != '\n' {
                        return vec![(pos + 1, groups)];
                    }
                }
                Vec::new()
            }
            Node::Class(class) => {
                if let Some(ch) = chars.get(pos).copied() {
                    if class.matches(ch, self.ignore_case) {
                        return vec![(pos + 1, groups)];
                    }
                }
                Vec::new()
            }
            Node::Start => {
                let ok = pos == 0
                    || (self.multiline && chars.get(pos.wrapping_sub(1)) == Some(&'\n'));
                if ok {
                    vec![(pos, groups)]
                } else {
                    Vec::new()
                }
            }
            Node::End => {
                let ok = pos == chars.len()
                    || (self.multiline && chars.get(pos) == Some(&'\n'));
                if ok {
                    vec![(pos, groups)]
                } else {
                    Vec::new()
                }
            }
            Node::WordBoundary(want) => {
                let prev = pos.checked_sub(1).and_then(|i| chars.get(i)).copied();
                let cur = chars.get(pos).copied();
                let is_boundary = prev.map(is_word_char).unwrap_or(false)
                    != cur.map(is_word_char).unwrap_or(false);
                if is_boundary == *want {
                    vec![(pos, groups)]
                } else {
                    Vec::new()
                }
            }
            Node::Group { index, node } => {
                let mut out = Vec::new();
                for (end, mut g) in self.eval(node, chars, pos, groups, budget) {
                    if *index < g.len() {
                        g[*index] = Some((pos, end));
                    }
                    out.push((end, g));
                }
                out
            }
            Node::Backref(index) => {
                let Some(Some((s, e))) = groups.get(*index).copied() else {
                    return Vec::new();
                };
                let len = e - s;
                if pos + len > chars.len() {
                    return Vec::new();
                }
                for i in 0..len {
                    if !char_eq(chars[s + i], chars[pos + i], self.ignore_case) {
                        return Vec::new();
                    }
                }
                vec![(pos + len, groups)]
            }
            Node::NamedBackref(name) => {
                let Some((_, index)) = self.named.iter().find(|(n, _)| n == name) else {
                    return Vec::new();
                };
                self.eval(&Node::Backref(*index), chars, pos, groups, budget)
            }
            Node::Lookahead { positive, node } => {
                let results = self.eval(node, chars, pos, groups.clone(), budget);
                if *positive {
                    if let Some((_, out_groups)) = results.into_iter().next() {
                        let mut merged = groups;
                        for (i, g) in out_groups.into_iter().enumerate() {
                            if i < merged.len() && merged[i].is_none() {
                                merged[i] = g;
                            }
                        }
                        vec![(pos, merged)]
                    } else {
                        Vec::new()
                    }
                } else if results.is_empty() {
                    vec![(pos, groups)]
                } else {
                    Vec::new()
                }
            }
            Node::Lookbehind { positive, node } => {
                let mut found: Option<Groups> = None;
                for start in (0..=pos).rev() {
                    let mut b = *budget;
                    if let Some((end, out)) =
                        self.eval(node, chars, start, groups.clone(), &mut b).into_iter().find(|(end, _)| *end == pos)
                    {
                        let _ = end;
                        found = Some(out);
                        break;
                    }
                }
                if *positive {
                    if let Some(out_groups) = found {
                        let mut merged = groups;
                        for (i, g) in out_groups.into_iter().enumerate() {
                            if i < merged.len() && g.is_some() {
                                merged[i] = g;
                            }
                        }
                        vec![(pos, merged)]
                    } else {
                        Vec::new()
                    }
                } else if found.is_none() {
                    vec![(pos, groups)]
                } else {
                    Vec::new()
                }
            }
            Node::Concat(items) => {
                let mut states = vec![(pos, groups)];
                for item in items {
                    let mut next = Vec::new();
                    for (p, g) in states {
                        let results = self.eval(item, chars, p, g, budget);
                        next.extend(results);
                        if next.len() > 4096 {
                            next.truncate(4096);
                            break;
                        }
                    }
                    if next.is_empty() {
                        return Vec::new();
                    }
                    states = next;
                }
                states
            }
            Node::Alt(branches) => {
                let mut out = Vec::new();
                for branch in branches {
                    out.extend(self.eval(branch, chars, pos, groups.clone(), budget));
                    if out.len() > 4096 {
                        out.truncate(4096);
                        break;
                    }
                }
                out
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
            } => self.eval_repeat(node, chars, pos, groups, 0, *min, *max, *greedy, budget),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_repeat(
        &self,
        node: &Node,
        chars: &[char],
        pos: usize,
        groups: Groups,
        count: usize,
        min: usize,
        max: Option<usize>,
        greedy: bool,
        budget: &mut usize,
    ) -> Vec<(usize, Groups)> {
        let can_more = max.map(|m| count < m).unwrap_or(true);
        let mut more_results = Vec::new();
        if can_more {
            for (next_pos, next_groups) in self.eval(node, chars, pos, groups.clone(), budget) {
                if next_pos == pos {
                    if count + 1 >= min {
                        more_results.push((next_pos, next_groups));
                    }
                } else {
                    more_results.extend(self.eval_repeat(
                        node,
                        chars,
                        next_pos,
                        next_groups,
                        count + 1,
                        min,
                        max,
                        greedy,
                        budget,
                    ));
                }
                if more_results.len() > 4096 {
                    more_results.truncate(4096);
                    break;
                }
            }
        }
        let mut out = Vec::new();
        if greedy {
            out.extend(more_results);
            if count >= min {
                out.push((pos, groups));
            }
        } else {
            if count >= min {
                out.push((pos, groups));
            }
            out.extend(more_results);
        }
        out
    }
}
