//! Attach bounded alternatives to word-timed references without changing either clock.
use super::*;
use regex::Regex;
use std::sync::LazyLock;

macro_rules! pattern {
    ($s:literal) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).expect("fixed pattern"));
        &*RE
    }};
}
fn reference() -> &'static Regex {
    pattern!(r"(?i)\b(this|that|these|those|here|there)\b")
}

#[derive(Default)]
struct Clues {
    command: Option<&'static str>,
    proposal: bool,
    retrospective: bool,
    revisit: bool,
    ring: bool,
    rectangle: bool,
    arrow: bool,
    underline: bool,
    past: bool,
    new_view: bool,
    plural: bool,
    next: bool,
    previous: bool,
    moving: bool,
    keep: bool,
    latest: bool,
    original: bool,
    source: bool,
    destination: bool,
    correction: bool,
    following: bool,
    undo_word: bool,
}

fn clues(words: &[Value], i: usize, m: &regex::Match<'_>) -> Clues {
    let word = text(&words[i]["text"]);
    let mut left = words[i.saturating_sub(4)..i]
        .iter()
        .map(|w| text(&w["text"]).trim())
        .collect::<Vec<_>>()
        .join(" ");
    left.push(' ');
    left.push_str(&word[..m.start()]);
    let mut rest = word[m.end()..].to_string();
    for w in words[i + 1..].iter().take(5) {
        let s = text(&w["text"]);
        if reference().is_match(s) {
            break;
        }
        rest.push(' ');
        rest.push_str(s);
    }
    let rest = rest.to_lowercase();
    let right: HashSet<_> = rest.split(|c: char| !c.is_ascii_lowercase()).collect();
    let any = |list: &str| list.split_whitespace().any(|w| right.contains(w));
    let command = if let Some(cap) =
        pattern!(r"(?i)\b(undo|redo)(?:\s+(?:just|only|please))?[\s,]*$").captures(&left)
    {
        Some(if cap[1].eq_ignore_ascii_case("undo") {
            "undo"
        } else {
            "redo"
        })
    } else if pattern!(r"(?i)\b(scratch|lose|never mind|forget)\s*$").is_match(&left)
        || any("back") && pattern!(r"(?i)\btake\s*$").is_match(&left)
    {
        Some("undo")
    } else {
        None
    };
    let scroll = any("scroll scrolling scrolled");
    Clues {
        command,
        proposal: pattern!(
            r"(?i)\b(imagine|picture|suppose|maybe|thinking|how about|let's say|see if)\s*$"
        )
        .is_match(&left),
        retrospective: any("was drew drawn already previously")
            || pattern!(
                r"(?i)\b(drew|made|adjust|resize|reduce|shave|fix|shrink|second guessing)\b"
            )
            .is_match(&left),
        revisit: any("again original") || pattern!(r"(?i)\bback\b").is_match(&left),
        ring: any("circle loop outline oval ring pen"),
        rectangle: any("box rectangle square panel"),
        arrow: any("arrow connector"),
        underline: any("underline horizontal"),
        past: any("earlier previous") || any("before") && scroll,
        new_view: any("new latest below") || any("after") && scroll,
        plural: matches!(m.as_str().to_ascii_lowercase().as_str(), "these" | "those"),
        next: any("next"),
        previous: any("earlier previous last"),
        moving: pattern!(r"(?i)\b(move|put|drag|copy|bring|send|place|shift)\b").is_match(&left),
        keep: any("instead") || pattern!(r"(?i)\b(keep|leave|use|save)\b").is_match(&left),
        latest: any("latest"),
        original: any("original first"),
        ..Clues::default()
    }
}

struct Request {
    phrase: usize,
    word: String,
    lo: i64,
    hi: i64,
    started: i64,
    clues: Clues,
    choices: Vec<Value>,
}
impl Request {
    fn mid(&self) -> f64 {
        (self.lo + self.hi) as f64 / 2.
    }
    fn prefer(&mut self, name: &str) {
        if let Some(n) = self.choices.iter().position(|v| id(v) == name) {
            self.choices[..=n].rotate_right(1)
        }
    }
}
fn requests(parts: &[&[Value]], sayings: &[Value]) -> Vec<Request> {
    let mut all: Vec<Request> = vec![];
    for (phrase, &words) in parts.iter().enumerate() {
        let previous = sayings[..phrase].last();
        for (i, w) in words.iter().enumerate() {
            let Some(m) = reference().find(text(&w["text"])) else {
                continue;
            };
            let mut c = clues(words, i, &m);
            let (lo, hi) = (ms(&w["from_ms"]), ms(&w["to_ms"]));
            let mut began = ms(&words[0]["from_ms"]);
            if let Some(prev) = previous {
                let line = text(&prev["text"]);
                if lo - end(prev) <= 1250 && pattern!(r"(?i)\bback\b").is_match(line) {
                    c.revisit = true
                }
                if (0..=1000).contains(&(began - end(prev)))
                    && !sentence_end(line)
                    && !reference().is_match(line)
                {
                    began = start(prev)
                }
            }
            if let Some(last) = all.last_mut().filter(|r| (0..=2500).contains(&(lo - r.hi))) {
                let prior = &mut last.clues;
                prior.following = c.command.is_some() && prior.command == c.command;
                if prior.moving
                    && matches!(m.as_str().to_ascii_lowercase().as_str(), "here" | "there")
                {
                    prior.source = true;
                    c.destination = true;
                }
                if c.command == Some("undo") && prior.destination && lo - last.hi <= 1500 {
                    prior.undo_word = true
                }
                if prior.command == Some("undo")
                    && (c.keep
                        || c.original
                        || previous.is_some_and(|p| {
                            pattern!(r"(?i)\b(keep|leave|use|save)\s*$").is_match(text(&p["text"]))
                        }))
                {
                    c.correction = true
                }
            }
            all.push(Request {
                phrase,
                word: m.as_str().to_string(),
                lo,
                hi,
                started: began.max(lo - 1200),
                clues: c,
                choices: vec![],
            });
        }
    }
    all
}

fn midpoint(e: &Value) -> f64 {
    (start(e) + end(e)) as f64 / 2.
}
fn offscreen(e: &Value, view: Option<&Value>) -> bool {
    let Some(v) = view else { return false };
    if surface(e) != "sketch" || end(e) > start(v) || array(&v["canvas"]).len() < 2 {
        return false;
    }
    let b = if kind(e) == "box" { e } else { &e["bounds"] };
    if !b.is_object() {
        return false;
    }
    let (x, y) = (number(&b["x"]), number(&b["y"]));
    let (l, t, z) = (
        number(&v["view"][0]),
        number(&v["view"][1]),
        number(&v["view"][2]),
    );
    x + number(&b["width"]) < l
        || y + number(&b["height"]) < t
        || (x - l) * z > number(&v["canvas"][0])
        || (y - t) * z > number(&v["canvas"][1])
}

fn rank(r: &Request, e: &Value, gap: i64, crossed: bool) -> (i64, bool, i64) {
    let c = &r.clues;
    let group = array(&e["box_ids"]);
    let mut score = gap;
    if !crossed {
        let matched = if c.arrow {
            kind(e) == "arrow"
        } else {
            c.underline
                && kind(e) == "pen"
                && group.is_empty()
                && number(&e["bounds"]["width"]) > 2. * number(&e["bounds"]["height"])
        };
        if matched {
            score -= 2200
        } else if c.ring && !group.is_empty() {
            score -= 2600
        } else if c.plural && group.len() > 1 {
            score -= 2400
        } else if c.rectangle && kind(e) == "box" {
            score -= 1300
        } else if !group.is_empty()
            && !c.rectangle
            && ((start(e) <= r.hi && end(e) >= r.started) || (start(e) > r.hi && !c.previous))
        {
            score -= 1550
        }
        if c.proposal && start(e) >= r.lo - 120 {
            score -= 1800
        } else if c.retrospective && end(e) <= r.hi && (!c.rectangle || kind(e) == "box") {
            score -= 1550
        }
        if c.next && start(e) >= r.lo {
            score -= 1600
        } else if c.previous && end(e) <= r.hi {
            score -= 950
        }
    }
    (score, op(e) != "point", gap)
}

fn description(s: &str) -> Option<&'static str> {
    static HINTS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
        let mut map = HashMap::new();
        for (tool,terms) in [
            ("text","text label title heading word name font caption note letter sentence spelling abbreviation paragraph phrase typo wording message warning description spell rename reword rewrite translate uppercase lowercase bold italic headline subtitle annotation number"),
            ("box","box rectangle square frame panel container border block area region section space layout tile card grid column row corner margin inset crop padding height width taller shorter wider narrower bounds badge sidebar window placeholder thumbnail quadrant"),
            ("arrow","arrow connector connect direct lead point flow route direction turn travel follow transition exit entrance motion destination vector redirect navigate trajectory"),
            ("pen","pen stroke sketch curve bend squiggle doodle line trace arc wave outline contour freehand scribble smooth jagged angular winding steep curved wavy uneven handwriting brush kink wiggle spiral dashed slope")
        ] {map.extend(terms.split_whitespace().map(|term|(term,tool)))}
        map
    });
    let s = s.to_lowercase();
    let mut kinds: HashSet<_> = s
        .split(|c: char| !c.is_ascii_lowercase())
        .filter_map(|w| HINTS.get(w).copied())
        .collect();
    if pattern!(r"\b(?:take|make|go) (?:a )?(?:left|right)\b").is_match(&s) {
        kinds.insert("arrow");
    }
    if pattern!(r"\b(?:close[ -]?up|zoom in|magnify)\b").is_match(&s) {
        kinds.insert("box");
    }
    if kinds.len() == 1 {
        kinds.into_iter().next()
    } else {
        None
    }
}

fn bend(p: &[Value]) -> f64 {
    let (Some(a), Some(b)) = (p.first(), p.last()) else {
        return 0.;
    };
    let (x, y) = (number(&a[0]), number(&a[1]));
    let (dx, dy) = (number(&b[0]) - x, number(&b[1]) - y);
    let squared = dx * dx + dy * dy;
    if squared < 256. {
        return 0.;
    }
    let cross = p
        .iter()
        .step_by((p.len() / 12).max(1))
        .map(|q| (dx * (number(&q[1]) - y) - dy * (number(&q[0]) - x)).abs())
        .fold(0., f64::max);
    (4. * cross / squared).min(1.)
}

// Speech says undo or redo. The eraser and its reversal have the same effect.
fn command(e: &Value) -> &str {
    match op(e) {
        "erase" => "undo",
        "restore" => "redo",
        other => other,
    }
}

struct Timeline<'a> {
    shapes: TimeIndex<'a>,
    edits: TimeIndex<'a>,
    boundaries: TimeIndex<'a>,
    views: Vec<&'a Value>,
    objects: HashMap<&'a str, &'a Value>,
    changes: HashMap<&'a str, Vec<i64>>,
    interactions: HashMap<&'a str, i64>,
    raw: &'a [Value],
}
impl<'a> Timeline<'a> {
    fn new(steps: &'a [Value], raw: &'a [Value]) -> Self {
        let mut objects = HashMap::new();
        let mut changes: HashMap<_, Vec<_>> = HashMap::new();
        let mut interactions = HashMap::new();
        for e in steps {
            if op(e) == "draw" && !id(e).is_empty() {
                objects.insert(id(e), e);
            }
            if matches!(op(e), "move" | "edit") {
                continue;
            }
            for target in e.get("target").into_iter().chain(array(&e["targets"])) {
                changes.entry(text(target)).or_default().push(end(e));
                if e["reason"] == "interact" && surface(e) == "screen" {
                    interactions.insert(text(target), end(e));
                }
            }
        }
        for times in changes.values_mut() {
            times.sort_unstable()
        }
        let mut views: Vec<_> = steps
            .iter()
            .filter(|e| op(e) == "view" && surface(e) == "sketch")
            .collect();
        views.sort_by_key(|e| start(e));
        Self {
            shapes: TimeIndex::new(steps.iter().filter(|e| {
                matches!(op(e), "draw" | "point")
                    && !id(e).is_empty()
                    && e.get("restored_line").is_none()
                    && e.get("piece_of").is_none()
            })),
            edits: TimeIndex::new(steps.iter().filter(|e| {
                // These two keep a mark visible. They never answer an undo.
                e.get("target").is_some() && !matches!(op(e), "move" | "edit")
            })),
            boundaries: TimeIndex::new(
                steps
                    .iter()
                    .filter(|e| matches!(op(e), "clear" | "record" | "stop" | "view")),
            ),
            objects,
            changes,
            interactions,
            views,
            raw,
        }
    }
    fn samples(&self, e: &Value) -> &'a [Value] {
        self.raw
            .get(ms(&e["source_line"]).saturating_sub(1) as usize)
            .map(|raw| array(&raw["points"]))
            .unwrap_or_default()
    }
    fn hidden(&self, e: &Value, t: i64) -> bool {
        self.changes
            .get(id(e))
            .is_some_and(|v| v.partition_point(|&x| x <= t) % 2 == 1)
    }
    fn blocked(&self, s: &str, a: i64, b: i64) -> bool {
        self.boundaries
            .overlap(a.min(b) + 1, a.max(b))
            .any(|e| surface(e) == s && op(e) != "view" && e["reason"] != "interact")
    }
    fn boundary(&self, s: &str, a: i64, b: i64) -> bool {
        self.boundaries.overlap(a, b).any(|e| surface(e) == s)
    }
    fn undo(&self, r: &Request, target: Option<&str>) -> Option<&'a Value> {
        self.edits
            .overlap(r.lo - 1500, r.hi + 1500)
            .filter(|e| {
                command(e) == "undo" && target.is_none_or(|name| name == text(&e["target"]))
            })
            .min_by_key(|e| (2 * start(e) - r.lo - r.hi).abs())
    }

    /// A description may promote one ordinary alternative. Never override a historical link.
    fn describe(&self, r: &mut Request, say: &Value) {
        let s = text(&say["text"]);
        let c = &r.clues;
        if r.choices.len() < 2
            || reference().find_iter(s).count() != 1
            || c.command.is_some()
            || c.correction
            || c.source
            || c.destination
            || c.plural
            || c.next
            || c.previous
            || c.past
            || c.new_view
            || c.revisit
            || c.proposal
            || c.latest
            || c.original
            || c.underline
            || c.retrospective
        {
            return;
        }
        if r.choices.iter().any(|v| {
            v.as_object().is_none_or(|a| a.len() != 2)
                || self
                    .objects
                    .get(id(v))
                    .is_none_or(|e| !matches!(kind(e), "text" | "box" | "arrow" | "pen"))
        }) {
            return;
        }
        let Some(tool) = description(s) else { return };
        let named = match tool {
            "text" => pattern!(r"(?i)\btext\b"),
            "box" => pattern!(r"(?i)\bbox\b"),
            "arrow" => pattern!(r"(?i)\barrow\b"),
            _ => pattern!(r"(?i)\bpen\b"),
        }
        .is_match(s);
        if c.ring && !(tool == "pen" && named) {
            return;
        }
        let t = r.mid();
        let mut best = None;
        for v in &r.choices {
            let e = self.objects[id(v)];
            if (!named && ms(&v["gap_ms"]) > 1750) || kind(e) != tool {
                continue;
            }
            let gap = (start(e) as f64 - t).max(t - end(e) as f64).max(0.);
            let mut score = (end(e) - start(e)).min(1000) as f64 - gap;
            if tool == "pen" {
                score += 1000. * bend(self.samples(e))
            }
            if best.is_none_or(|(old, _)| score > old) {
                best = Some((score, id(e)))
            }
        }
        if let Some((_, winner)) = best {
            r.prefer(winner)
        }
    }

    fn commands(
        &self,
        r: &mut Request,
        cmd: &str,
        previous: Option<i64>,
        next: Option<&Request>,
    ) -> Option<i64> {
        let mut candidates = vec![];
        for edit in self.edits.overlap(r.lo - 1500, r.hi + 1500) {
            if command(edit) != cmd {
                continue;
            }
            let Some(target) = self.objects.get(text(&edit["target"])) else {
                continue;
            };
            if kind(target) == "text" && end(target) > r.hi
                || self.blocked(surface(edit), r.lo, start(edit))
            {
                continue;
            }
            let gap = (r.lo - end(edit)).max(start(edit) - r.hi).max(0);
            candidates.push((start(edit), gap, id(target)));
        }
        let passed = |t: i64| previous.is_some_and(|p| t <= p);
        candidates.sort_by_key(|&(t, g, _)| (passed(t), g));
        if let Some(next) = next.filter(|_| candidates.len() > 1) {
            // Compare spacing of successive commands under a common delay.
            let later: Vec<_> = self
                .edits
                .overlap(next.lo - 1500, next.hi + 1500)
                .filter(|e| command(e) == cmd)
                .map(start)
                .collect();
            let period = next.lo + next.hi - r.lo - r.hi;
            candidates.sort_by_key(|&(t, g, _)| {
                let residual = later
                    .iter()
                    .filter(|&&u| u > t)
                    .map(|&u| (2 * (u - t) - period).abs())
                    .min()
                    .unwrap_or(3000);
                (passed(t), 2 * residual + g)
            });
        }
        let mut seen = HashSet::new();
        for &(_, gap, name) in &candidates {
            if seen.insert(name) {
                r.choices.push(json!({"id":name,"action":cmd,"gap_ms":gap}))
            }
            if r.choices.len() == 4 {
                break;
            }
        }
        candidates.first().map(|x| x.0)
    }

    fn correction(&self, r: &Request, prev: &Request) -> Option<&'a Value> {
        if r.clues.latest {
            return None;
        }
        let rejected = prev.choices.first()?;
        if rejected["action"] != "undo" {
            return None;
        }
        let target = *self.objects.get(id(rejected))?;
        let undo = self.undo(prev, Some(id(target)))?;
        let (t, s) = (start(undo), surface(undo));
        let comparable =
            |e: &&Value| surface(e) == s && kind(e) == kind(target) && id(e) != id(target);
        if r.clues.original {
            self.shapes
                .overlap(start(target) - 3000, start(target))
                .rev()
                .filter(comparable)
                .find(|e| end(e) <= start(target) && !self.hidden(e, t))
        } else {
            self.shapes
                .overlap(t, t + 2000)
                .filter(comparable)
                .find(|e| {
                    start(e) >= t
                        && !self.blocked(s, t, start(e))
                        && !self
                            .edits
                            .overlap(t + 1, start(e))
                            .any(|edit| surface(edit) == s)
                })
        }
    }

    fn pair(&self, src: &mut Request, dst: &mut Request, undo: Option<(&Value, f64)>) {
        // The time difference is robust to a common offset. Vectors and loops
        // have their own explicit targets, so do not replace those with boxes.
        for r in [&*src, &*dst] {
            if let Some(v) = r.choices.first() {
                if !array(&v["box_ids"]).is_empty()
                    || self
                        .objects
                        .get(id(v))
                        .is_some_and(|e| matches!(kind(e), "arrow" | "laser" | "text"))
                {
                    return;
                }
            }
        }
        let interval = dst.mid() - src.mid();
        let mut best = None;
        for a in &src.choices {
            let Some(&first) = self.objects.get(id(a)) else {
                continue;
            };
            if !matches!(kind(first), "box" | "pin") {
                continue;
            }
            for b in &dst.choices {
                let Some(&second) = self.objects.get(id(b)) else {
                    continue;
                };
                if !matches!(kind(second), "box" | "pin")
                    || surface(first) != surface(second)
                    || ms(&first["source_line"]) >= ms(&second["source_line"])
                {
                    continue;
                }
                if self
                    .boundaries
                    .overlap(end(first), start(second))
                    .any(|e| surface(e) == surface(first) && e["reason"] != "interact")
                {
                    continue;
                }
                let residual = (midpoint(second) - midpoint(first) - interval).abs();
                if residual > 1000. {
                    continue;
                }
                let mut cost = residual + 0.12 * (ms(&a["gap_ms"]) + ms(&b["gap_ms"])) as f64;
                if let Some((edit, word_ms)) = undo.filter(|(edit, _)| edit["target"] == b["id"]) {
                    let expected = end(edit) as f64 - midpoint(second);
                    let observed = word_ms - dst.mid();
                    let delta = (expected - observed).abs();
                    if delta < 450. {
                        cost -= 450. - delta
                    }
                }
                if best.is_none_or(|(old, _, _)| cost < old) {
                    best = Some((cost, id(first), id(second)))
                }
            }
        }
        if let Some((_, a, b)) = best {
            src.prefer(a);
            dst.prefer(b)
        }
    }

    fn nearby(&self, r: &mut Request, chosen: Option<&'a Value>, undo: Option<&Value>) {
        let (lo, hi, c) = (r.lo, r.hi, &r.clues);
        let paired = c.source || c.destination;
        let view = self.views[..self.views.partition_point(|e| start(e) <= lo)]
            .last()
            .copied();
        let switch = if paired || c.new_view || c.past {
            self.boundaries
                .overlap(lo - 1200, hi + 1200)
                .rev()
                .find(|e| e["reason"] == "interact")
                .map(start)
        } else {
            None
        };
        let mut pool: Vec<_> = self.shapes.overlap(lo - 3000, hi + 2300).collect();
        let mut revisit = HashMap::new();
        if let Some(v) = view.filter(|e| lo - start(e) <= 2500) {
            for key in array(&v["in_view"]).iter().take(6) {
                let Some(&e) = self.objects.get(text(key)) else {
                    continue;
                };
                if surface(e) == "sketch"
                    && end(e) <= start(v)
                    && revisit.insert(id(e), start(v)).is_none()
                    && end(e) < lo - 3000
                {
                    pool.push(e);
                }
            }
        }
        let mut restored = HashMap::new();
        for edit in self
            .edits
            .overlap(lo - 1200, lo)
            .filter(|e| command(e) == "redo")
        {
            let Some(&e) = self.objects.get(text(&edit["target"])) else {
                continue;
            };
            if end(e) < lo - 3000
                && restored.insert(id(e), end(edit)).is_none()
                && !revisit.contains_key(id(e))
            {
                pool.push(e)
            }
        }
        if let Some(e) = chosen.filter(|e| {
            end(e) < lo - 3000 && !restored.contains_key(id(e)) && !revisit.contains_key(id(e))
        }) {
            pool.push(e);
        }
        let mut ranked = vec![];
        for e in pool {
            let (a, b, s, name) = (start(e), end(e), surface(e), id(e));
            if (a > hi && self.blocked(s, hi, a)) || (b < lo && self.blocked(s, b, lo)) {
                continue;
            }
            let preferred = chosen.is_some_and(|x| id(x) == name);
            if a > hi + 1000 && !paired {
                if array(&e["box_ids"]).is_empty() && !c.next && !c.proposal && !preferred {
                    continue;
                }
                if self.boundary(s, hi, a) {
                    continue;
                }
            }
            if kind(e) == "text" && b > hi {
                continue;
            }
            let historical = undo.is_some_and(|u| {
                text(&u["target"]) == name
                    && (0..=1200).contains(&(lo - end(u)))
                    && !self.boundary(s, end(u), lo)
            });
            let mut crossed = None;
            if self.hidden(e, lo) && !historical {
                let Some(&t) = self.interactions.get(name) else {
                    continue;
                };
                let window = if paired || c.past { 1200 } else { 600 };
                if !(0..=window).contains(&(lo - t)) || self.boundary("screen", t + 1, lo) {
                    continue;
                }
                crossed = Some(t);
            }
            let seen = if c.revisit || lo - b > 3000 {
                revisit.get(name).copied().unwrap_or(0)
            } else {
                0
            };
            let last = b.max(seen).max(restored.get(name).copied().unwrap_or(0));
            let gap = (lo - last).max(a - hi).max(0);
            let mut previous = offscreen(e, view);
            if previous
                && !(c.revisit || c.new_view)
                && view.is_some_and(|v| lo - start(v) <= 650)
                && b >= lo - 1150
            {
                previous = false;
            }
            if let Some(t) = switch.filter(|_| s == "screen" && (c.new_view || c.past)) {
                previous = a < t
            }
            let prefer_past = c.past && (switch.is_some() || view.is_some());
            let key = (
                !preferred,
                previous != prefer_past,
                rank(r, e, gap, crossed.is_some()),
            );
            ranked.push((key, e, gap, crossed))
        }
        ranked.sort_by_key(|x| x.0);
        for (_, e, gap, crossed) in ranked.into_iter().take(if paired { 6 } else { 4 }) {
            let name = id(e);
            let mut candidate = json!({"id":name,"gap_ms":gap});
            if let Some(t) = revisit.get(name) {
                candidate["in_view_ms"] = json!(t)
            }
            if let Some(t) = restored.get(name) {
                candidate["redo_ms"] = json!(t)
            }
            if !array(&e["box_ids"]).is_empty() {
                candidate["box_ids"] = e["box_ids"].clone()
            }
            if let Some(t) = crossed {
                candidate["before_interact_ms"] = json!(t)
            } else if let Some(u) =
                undo.filter(|u| text(&u["target"]) == name && end(u) <= lo && self.hidden(e, lo))
            {
                candidate["before_undo_ms"] = u["end_ms"].clone()
            }
            if let Some(v) = view.filter(|_| offscreen(e, view)) {
                candidate["offscreen_at_view_ms"] = v["start_ms"].clone()
            }
            if let Some(t) = switch.filter(|&t| surface(e) == "screen" && hi < t && t <= start(e)) {
                candidate["after_interact_ms"] = json!(t)
            }
            if op(e) == "point" {
                let pts = self.samples(e);
                let idx = pts
                    .partition_point(|p| ms(&p[2]) <= (lo + hi).div_euclid(2))
                    .saturating_sub(1);
                if let Some(sample) = pts.get(idx) {
                    let hits = array(&e["hits"]);
                    let j = hits
                        .partition_point(|h| ms(&h["ms"]) <= ms(&sample[2]))
                        .saturating_sub(1);
                    if let Some(hit) = hits.get(j) {
                        candidate["point"] = sample.clone();
                        candidate["near_boxes"] = hit["near_boxes"].clone();
                    }
                }
            }
            r.choices.push(candidate);
        }
    }
}

pub(super) fn align(parts: &[&[Value]], sayings: &mut [Value], steps: &[Value], raw: &[Value]) {
    let mut all = requests(parts, sayings);
    if all.is_empty() {
        return;
    }
    let timeline = Timeline::new(steps, raw);
    let mut previous_command = None;
    let mut previous_ms = None;
    for i in 0..all.len() {
        let (prior, rest) = all.split_at_mut(i);
        let Some((r, following)) = rest.split_first_mut() else {
            break;
        };
        let next = following.first();
        if let Some(cmd) = r.clues.command {
            let previous = if previous_command == Some(cmd) {
                previous_ms
            } else {
                None
            };
            let repeated = next.filter(|_| r.clues.following);
            previous_ms = timeline.commands(r, cmd, previous, repeated);
            previous_command = Some(cmd);
            if !r.choices.is_empty() {
                continue;
            }
        } else {
            previous_command = None
        }
        let chosen = prior
            .last()
            .filter(|_| r.clues.correction)
            .and_then(|last| timeline.correction(r, last));
        let undo = next
            .filter(|_| r.clues.undo_word)
            .and_then(|word| timeline.undo(word, None).map(|e| (e, word.mid())));
        timeline.nearby(r, chosen, undo.map(|(e, _)| e));
        if let Some(last) = prior.last_mut().filter(|_| r.clues.destination) {
            timeline.pair(last, r, undo)
        }
    }
    // A source and destination can span two phrases. Finalize only after
    // all references have had a chance to reorder their preceding source.
    for mut r in all {
        if r.choices.is_empty() {
            continue;
        }
        if r.clues.source
            && r.choices.len() > 4
            && !r.choices[..4]
                .iter()
                .any(|v| v.get("before_interact_ms").is_some())
        {
            if let Some(i) = r.choices[4..]
                .iter()
                .position(|v| v.get("before_interact_ms").is_some())
            {
                r.choices.swap(3, i + 4)
            }
        }
        r.choices.truncate(4);
        let say = &mut sayings[r.phrase];
        timeline.describe(&mut r, say);
        if say.get("references").is_none() {
            say["references"] = json!([])
        }
        if let Some(refs) = say["references"].as_array_mut() {
            refs.push(json!({"word":r.word,"start_ms":r.lo,"end_ms":r.hi,"candidates":r.choices}))
        }
    }
}
