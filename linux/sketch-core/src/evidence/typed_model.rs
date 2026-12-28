//! For tests only. A small model of the board and of what the app sends when
//! someone types, undoes, erases, recolors or moves labels in any order. It
//! knows one rule: after a pause, each typed wording that is on the board and
//! was never answered is asked once, oldest first. Nothing else is.
use serde_json::{json, Value};

#[derive(Clone)]
struct Mark {
    // Stays the same when a new color replaces the label.
    key: usize,
    words: Option<String>,
    typed: bool,
}

enum Step {
    Mark,
    // Where, then the words before and after.
    Edit(usize, Mark, Mark),
    Erase(usize, Mark),
    Move(usize),
}

enum Undone {
    Mark(Mark),
    Step(Step),
}

pub struct Model {
    seed: u64,
    keys: usize,
    shown: Vec<Mark>,
    // What Undo takes back next, and what Redo brings back.
    done: Vec<Step>,
    undone: Vec<Undone>,
    // Every typed wording in the order it first appeared.
    seen: Vec<(usize, String)>,
    answered: Vec<(usize, String)>,
    pub log: Vec<String>,
}

impl Model {
    pub fn new(seed: u64) -> Self {
        Self {
            seed: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            keys: 0,
            shown: vec![],
            done: vec![],
            undone: vec![],
            seen: vec![],
            answered: vec![],
            log: vec![],
        }
    }

    pub fn below(&mut self, n: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 33) as usize % n
    }

    /// What a pause now has to ask.
    pub fn waiting(&self) -> Vec<String> {
        let on_board = |(key, words): &&(usize, String)| {
            self.shown
                .iter()
                .any(|m| m.typed && m.key == *key && m.words.as_ref() == Some(words))
        };
        self.seen
            .iter()
            .filter(|w| !self.answered.contains(w))
            .filter(on_board)
            .map(|(_, words)| words.clone())
            .collect()
    }

    pub fn answer(&mut self) {
        let words = self.waiting();
        let asked = self.seen.iter().filter(|(_, w)| words.contains(w));
        self.answered.extend(asked.cloned().collect::<Vec<_>>());
        self.log.push(format!("answered {words:?}"));
    }

    /// Follow starts. It never acts on what was written before.
    pub fn start(&mut self) {
        self.answered = self.seen.clone();
        self.log.push("follow starts".into());
    }

    fn note(&mut self, mark: &Mark) {
        if let (true, Some(words)) = (mark.typed, &mark.words) {
            let wording = (mark.key, words.clone());
            if !self.seen.contains(&wording) {
                self.seen.push(wording);
            }
        }
    }

    fn row(mark: &Mark) -> Value {
        let mut row = json!({"action":"draw","tool":"box","surface":"sketch","ms":1,
            "color":"#20242A","width":3,"size":[1200,800],"points":[[300,300,1],[340,330,1]]});
        if let Some(words) = &mark.words {
            row["tool"] = json!("text");
            row["points"] = json!([[600, 500, 1]]);
            row["extent"] = json!([600, 500, 900, 524]);
            row["font_px"] = json!(18);
            row["text"] = json!(words);
            if mark.typed {
                row["typed"] = json!(true);
            }
        }
        row
    }

    fn edit(at: usize, mark: &Mark) -> Value {
        let mut row = json!({"action":"edit","surface":"sketch","at":at,"ms":1,
            "text":mark.words,"extent":[600,500,900,524]});
        if mark.typed {
            row["typed"] = json!(true);
        }
        row
    }

    fn label(&mut self) -> Option<usize> {
        let labels: Vec<_> = (0..self.shown.len())
            .filter(|&i| self.shown[i].words.is_some())
            .collect();
        (!labels.is_empty()).then(|| labels[self.below(labels.len())])
    }

    fn act(&mut self, what: String, step: Step) {
        self.log.push(what);
        self.done.push(step);
        self.undone.clear();
    }

    /// One thing the person does, as the commands that the app sends for it.
    pub fn step(&mut self) -> Vec<Value> {
        let kind = self.below(20);
        match kind {
            0..=6 => {
                self.keys += 1;
                let key = self.keys;
                // Mostly typed words, sometimes a paste or a plain box.
                let mark = Mark {
                    key,
                    words: (kind != 6).then(|| format!("words {key}")),
                    typed: kind < 5,
                };
                self.note(&mark);
                let row = Self::row(&mark);
                self.act(
                    format!("{} {key}", ["type", "paste", "box"][kind.saturating_sub(4)]),
                    Step::Mark,
                );
                self.shown.push(mark);
                vec![row]
            }
            7..=9 => {
                let Some(at) = self.label() else {
                    return vec![];
                };
                let before = self.shown[at].clone();
                self.keys += 1;
                let next = Mark {
                    words: Some(format!("words {} then {}", before.key, self.keys)),
                    // A paste spoils the label. Typing in a pasted one doesn't help.
                    typed: before.typed && kind != 9,
                    ..before.clone()
                };
                self.note(&next);
                let row = Self::edit(at, &next);
                self.act(
                    format!("edit {} typed={}", before.key, next.typed),
                    Step::Edit(at, before, next.clone()),
                );
                self.shown[at] = next;
                vec![row]
            }
            10..=13 => {
                let Some(step) = self.done.pop() else {
                    return vec![];
                };
                match step {
                    Step::Mark => {
                        let mark = self.shown.pop().unwrap();
                        self.log.push(format!("undo mark {}", mark.key));
                        self.undone.push(Undone::Mark(mark));
                        vec![json!({"action":"undo","surface":"sketch","ms":1})]
                    }
                    Step::Edit(at, before, after) => {
                        self.log.push(format!("undo edit {}", before.key));
                        let row = Self::edit(at, &before);
                        self.shown[at] = before.clone();
                        self.undone
                            .push(Undone::Step(Step::Edit(at, before, after)));
                        vec![row]
                    }
                    Step::Erase(at, mark) => {
                        self.log.push(format!("undo erase {}", mark.key));
                        self.shown.insert(at, mark.clone());
                        self.undone.push(Undone::Step(Step::Erase(at, mark)));
                        vec![json!({"action":"restore","surface":"sketch","at":at,"ms":1})]
                    }
                    Step::Move(at) => {
                        self.log.push(format!("undo move at {at}"));
                        self.undone.push(Undone::Step(Step::Move(at)));
                        vec![json!({"action":"move","surface":"sketch","at":at,"ms":1,"by":[-8,0]})]
                    }
                }
            }
            14 | 15 => {
                let (step, row) = match self.undone.pop() {
                    None => return vec![],
                    Some(Undone::Mark(mark)) => {
                        self.log.push(format!("redo mark {}", mark.key));
                        self.shown.push(mark);
                        (
                            Step::Mark,
                            json!({"action":"redo","surface":"sketch","ms":1}),
                        )
                    }
                    Some(Undone::Step(step)) => {
                        let row = match &step {
                            Step::Edit(at, _, after) => {
                                self.log.push(format!("redo edit {}", after.key));
                                self.shown[*at] = after.clone();
                                Self::edit(*at, after)
                            }
                            Step::Erase(at, mark) => {
                                self.log.push(format!("redo erase {}", mark.key));
                                self.shown.remove(*at);
                                json!({"action":"erase","surface":"sketch","at":at,"ms":1})
                            }
                            Step::Move(at) => {
                                self.log.push(format!("redo move at {at}"));
                                json!({"action":"move","surface":"sketch","at":at,"ms":1,"by":[8,0]})
                            }
                            Step::Mark => unreachable!("a mark comes back as a mark"),
                        };
                        (step, row)
                    }
                };
                self.done.push(step);
                vec![row]
            }
            16 | 17 => {
                let Some(at) = self.label() else {
                    return vec![];
                };
                let mark = self.shown.remove(at);
                self.act(format!("erase {}", mark.key), Step::Erase(at, mark));
                vec![json!({"action":"erase","surface":"sketch","at":at,"ms":1})]
            }
            18 => {
                let Some(at) = self.label() else {
                    return vec![];
                };
                self.act(format!("move at {at}"), Step::Move(at));
                vec![json!({"action":"move","surface":"sketch","at":at,"ms":1,"by":[8,0]})]
            }
            _ => match self.below(3) {
                // A new color. Undo stops here, so the model stays small.
                0 => {
                    let Some(at) = self.label() else {
                        return vec![];
                    };
                    let mut piece = Self::row(&self.shown[at]);
                    piece["piece"] = json!(true);
                    piece["at"] = json!(at);
                    self.log.push(format!("recolor {}", self.shown[at].key));
                    self.done.clear();
                    self.undone.clear();
                    vec![json!({"action":"batch","marks":[
                        {"action":"erase","surface":"sketch","at":at,"cut":1,"ms":1}, piece]})]
                }
                1 => {
                    self.log.push("scroll 26 times".into());
                    (0..26)
                        .map(|i| {
                            json!({"action":"view","surface":"sketch","ms":1,
                            "size":[1200,800],"view":[i,i,1]})
                        })
                        .collect()
                }
                _ => {
                    self.log.push("clear".into());
                    self.shown.clear();
                    self.done.clear();
                    self.undone.clear();
                    vec![json!({"action":"clear","surface":"sketch","ms":1})]
                }
            },
        }
    }
}
