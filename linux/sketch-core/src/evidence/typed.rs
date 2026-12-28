//! What the person typed on the board, and which of it Follow still has to answer.
use super::{id, text, Ink};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// Each wording is numbered by the step that first brought it. Taking it away
/// and putting it back, by any route, gives the same number again.
#[derive(Clone, Default)]
pub(super) struct Wording {
    pub(super) now: Option<usize>,
    seen: HashMap<String, usize>,
}
impl Ink {
    /// The typed labels on the board now, oldest wording first. Pasted, copied,
    /// agent-written and reopened labels aren't here. Only the newest are kept,
    /// so a page full of notes doesn't slow each mark down.
    pub fn typed(&self) -> Value {
        const COUNT: usize = 128;
        const BYTES: usize = 16 * 1024;
        let mut now: Vec<_> = self
            .typed
            .iter()
            .filter_map(|(&i, words)| Some((words.now?, &self.steps[i])))
            .filter(|(_, mark)| !self.hidden.contains(id(mark)))
            .collect();
        now.sort_unstable_by_key(|(n, _)| std::cmp::Reverse(*n));
        let mut size = 0;
        let mut found: Vec<_> = now
            .into_iter()
            .take(COUNT)
            .map(|(n, mark)| {
                json!({"n":n,"id":mark["id"],"surface":mark["surface"],
                    "words":super::context::label(&mark["text"])})
            })
            .take_while(|row| {
                size += text(&row["words"]).len();
                size <= BYTES
            })
            .collect();
        found.reverse();
        Value::Array(found)
    }
    pub(super) fn note_typed(&mut self, mark: usize, raw: &Value, n: usize) {
        let words = text(&raw["text"]);
        let mine = raw["typed"] == true
            && raw["source"] != "agent"
            && raw.get("restored_line").is_none()
            && !words.trim().is_empty();
        if mine {
            let label = self.typed.entry(mark).or_default();
            label.now = Some(*label.seen.entry(words.to_owned()).or_insert(n));
        } else if let Some(label) = self.typed.get_mut(&mark) {
            label.now = None;
        }
    }
}

/// The typed requests that still need an answer. This looks at the board as it is
/// instead of replaying how it got there. A label that was undone, erased, moved,
/// recolored or reworded and then put back is simply on the board again, with the
/// number its words had before.
pub struct Typed {
    // Steps before this were on the board when Follow started.
    start: u64,
    answered: HashSet<u64>,
    refused: HashMap<u64, u8>,
}

/// Each try is a provider turn, so a canvas that stays busy ends them.
const TRIES: u8 = 3;

pub struct Request {
    n: u64,
    pub id: String,
    pub words: String,
}

impl Typed {
    /// Follow starts now, with this many steps on the board.
    pub fn from(start: u64) -> Self {
        Self {
            start,
            answered: HashSet::new(),
            refused: HashMap::new(),
        }
    }

    pub fn answer(&mut self, requests: &[Request]) {
        self.answered.extend(requests.iter().map(|r| r.n));
    }

    /// The app turned these away while the board stood still. Each request has
    /// its own tries. Says if any has used them up and was given up.
    pub fn refuse(&mut self, requests: &[Request]) -> bool {
        let mut over = false;
        for r in requests {
            let tries = self.refused.entry(r.n).or_default();
            *tries += 1;
            if *tries >= TRIES {
                over = true;
                self.answered.insert(r.n);
            }
        }
        over
    }

    pub fn waiting(&self, labels: &[Value], surface: Option<&Value>) -> Vec<Request> {
        let screen = |v: Option<&Value>| v.is_some_and(|s| s == "screen");
        labels
            .iter()
            .filter(|row| screen(row.get("surface")) == screen(surface))
            .filter_map(|row| {
                Some(Request {
                    n: row["n"].as_u64()?,
                    id: row["id"].as_str()?.into(),
                    words: row["words"].as_str()?.into(),
                })
            })
            .filter(|r| r.n >= self.start && !self.answered.contains(&r.n))
            .collect()
    }

    /// One turn has room for this much. Give up the oldest, and say if any went.
    pub fn fit(&mut self, waiting: &mut Vec<Request>, room: usize) -> bool {
        let mut size = 0;
        let fit = waiting.iter().rev().take_while(|r| {
            // Quotes and new lines take more room in the prompt.
            size += json!(r.words).to_string().len();
            size <= room
        });
        let extra = waiting.len() - fit.count();
        self.answered.extend(waiting.drain(..extra).map(|r| r.n));
        extra > 0
    }
}

#[cfg(test)]
#[path = "typed_model.rs"]
mod typed_model;

#[cfg(test)]
mod tests {
    use super::super::array;
    use super::*;

    fn on_board(ink: &Ink) -> Vec<Value> {
        array(&ink.typed()).to_vec()
    }

    #[test]
    fn every_typed_wording_on_the_board_is_asked_once_whatever_happened() {
        for seed in 0..3000 {
            let mut model = typed_model::Model::new(seed);
            let mut ink = Ink::new();
            let mut typed = Typed::from(0);
            let begin = model.below(12);
            for turn in 0..60 {
                if turn == begin {
                    model.start();
                    typed = Typed::from(ink.steps.len() as u64);
                }
                for row in model.step() {
                    if row["action"] == "batch" {
                        array(&row["marks"]).iter().for_each(|r| {
                            ink.append(r);
                        });
                    } else {
                        ink.append(&row);
                    }
                }
                if turn >= begin && model.below(4) == 0 {
                    let asked = typed.waiting(&on_board(&ink), None);
                    let words: Vec<_> = asked.iter().map(|r| r.words.clone()).collect();
                    assert_eq!(words, model.waiting(), "seed {seed}: {:#?}", model.log);
                    typed.answer(&asked);
                    model.answer();
                }
            }
        }
    }

    #[test]
    fn only_words_the_person_typed_on_this_surface_can_be_a_request() {
        let label = json!({"action":"draw","tool":"text","surface":"sketch","ms":1,
            "points":[[60,50,1]],"text":"Add a step","typed":true});
        let typed = Typed::from(0);
        for (field, value) in [
            ("typed", Value::Null),
            ("source", json!("agent")),
            ("restored_line", json!(4)),
            ("text", json!(" ")),
            ("surface", json!("screen")),
        ] {
            let mut row = label.clone();
            row[field] = value;
            let mut ink = Ink::new();
            ink.append(&row);
            assert!(typed.waiting(&on_board(&ink), None).is_empty(), "{field}");
        }
        let mut ink = Ink::new();
        ink.append(&label);
        assert_eq!(typed.waiting(&on_board(&ink), None)[0].words, "Add a step");
        assert!(typed
            .waiting(&on_board(&ink), Some(&json!("screen")))
            .is_empty());
    }

    #[test]
    fn each_request_has_its_own_tries_when_the_canvas_refuses() {
        let mut ink = Ink::new();
        let mut write = |words: &str| {
            ink.append(
                &json!({"action":"draw","tool":"text","surface":"sketch","ms":1,
                "points":[[60,50,1]],"text":words,"typed":true}),
            );
            on_board(&ink)
        };
        let words = |asked: &[Request]| asked.iter().map(|r| r.words.clone()).collect::<Vec<_>>();
        let refuse = |typed: &mut Typed, board: &[Value]| {
            let asked = typed.waiting(board, None);
            typed.refuse(&asked)
        };
        let mut typed = Typed::from(0);
        let board = write("First");
        assert!(!refuse(&mut typed, &board));
        assert!(!refuse(&mut typed, &board));
        // It joins the first one on that one's last try, but keeps its own.
        let board = write("Second");
        assert!(refuse(&mut typed, &board));
        assert_eq!(words(&typed.waiting(&board, None)), ["Second"]);
        assert!(!refuse(&mut typed, &board));
        assert!(refuse(&mut typed, &board));
        assert!(typed.waiting(&board, None).is_empty());
    }

    #[test]
    fn too_many_typed_words_for_one_turn_give_up_the_oldest() {
        let mut ink = Ink::new();
        for i in 0..20 {
            ink.append(
                &json!({"action":"draw","tool":"text","surface":"sketch","ms":1,
                "points":[[60,50,1]],"text":format!("{i:03}{}", "x".repeat(590)),"typed":true}),
            );
        }
        let mut typed = Typed::from(0);
        let mut asked = typed.waiting(&on_board(&ink), None);
        assert_eq!(asked.len(), 20);
        assert!(typed.fit(&mut asked, 8 * 1024));
        assert_eq!(asked.len(), 8 * 1024 / 595);
        assert!(asked.last().unwrap().words.starts_with("019"));
        // The ones that went aren't asked again.
        assert_eq!(typed.waiting(&on_board(&ink), None).len(), asked.len());
        assert!(!typed.fit(&mut asked, 8 * 1024));
    }
}
