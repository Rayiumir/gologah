// Steam search: a small state machine fed by background requests.
// Each request carries the sequence number current when it started; answers
// for an older number are dropped (latest wins), so typing a new query while
// a slow one is in flight can't show stale results.

use gologah_core::games::Evaluation;
use gologah_core::steam::{self, SearchHit, SteamGame};
use rune::Waker;
use std::sync::mpsc::{Receiver, Sender, channel};

pub enum Phase {
    Idle,
    Searching,
    // `hits` holds the list; nothing chosen yet.
    Results,
    Loading { appid: u32, name: String },
    Loaded,
    Failed(String),
}

pub enum Msg {
    Hits {
        seq: u64,
        result: Result<Vec<SearchHit>, String>,
    },
    Details {
        seq: u64,
        result: Result<Box<SteamGame>, String>,
    },
}

pub struct SteamUi {
    pub phase: Phase,
    pub hits: Vec<SearchHit>,
    pub game: Option<SteamGame>,
    pub eval: Option<Evaluation>,
    seq: u64,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Default for SteamUi {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            phase: Phase::Idle,
            hits: Vec::new(),
            game: None,
            eval: None,
            seq: 0,
            tx,
            rx,
        }
    }
}

fn spawn(tx: Sender<Msg>, wake: Option<Waker>, job: impl FnOnce() -> Msg + Send + 'static) {
    std::thread::spawn(move || {
        if tx.send(job()).is_ok()
            && let Some(w) = wake
        {
            w();
        }
    });
}

impl SteamUi {
    pub fn search(&mut self, query: &str, wake: Option<Waker>) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.seq += 1;
        let seq = self.seq;
        self.phase = Phase::Searching;
        spawn(self.tx.clone(), wake, move || Msg::Hits {
            seq,
            result: steam::search(&q).map_err(|e| e.to_string()),
        });
    }

    pub fn open(&mut self, appid: u32, name: String, wake: Option<Waker>) {
        self.seq += 1;
        let seq = self.seq;
        self.phase = Phase::Loading { appid, name };
        spawn(self.tx.clone(), wake, move || Msg::Details {
            seq,
            result: steam::details(appid)
                .map(Box::new)
                .map_err(|e| e.to_string()),
        });
    }

    // Back from a loaded game to the result list.
    pub fn back(&mut self) {
        self.seq += 1;
        self.phase = if self.hits.is_empty() {
            Phase::Idle
        } else {
            Phase::Results
        };
    }

    // Apply finished requests. Returns true when something visible changed;
    // `loaded` is true when a new game needs evaluating.
    pub fn drain(&mut self) -> (bool, bool) {
        let (mut changed, mut loaded) = (false, false);
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Hits { seq, result } if seq == self.seq => {
                    changed = true;
                    match result {
                        Ok(h) if h.is_empty() => {
                            self.hits.clear();
                            self.phase = Phase::Failed(
                                gologah_core::i18n::t(
                                    "نتیجه‌ای پیدا نشد. نام انگلیسی بازی را امتحان کنید.",
                                    "No results. Try the game's English name.",
                                )
                                .into(),
                            );
                        }
                        Ok(h) => {
                            self.hits = h;
                            self.phase = Phase::Results;
                        }
                        Err(e) => self.phase = Phase::Failed(e),
                    }
                }
                Msg::Details { seq, result } if seq == self.seq => {
                    changed = true;
                    match result {
                        Ok(g) => {
                            self.game = Some(*g);
                            self.phase = Phase::Loaded;
                            loaded = true;
                        }
                        Err(e) => self.phase = Phase::Failed(e),
                    }
                }
                _ => {} // stale answer
            }
        }
        (changed, loaded)
    }

    // Show a fixed result (snapshot scenes).
    pub fn show(&mut self, hits: Vec<SearchHit>, game: Option<SteamGame>) {
        self.hits = hits;
        self.phase = if game.is_some() {
            Phase::Loaded
        } else {
            Phase::Results
        };
        self.game = game;
    }
}
