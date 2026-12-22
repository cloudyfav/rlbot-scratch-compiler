use crate::{Result, advance, ensure};
use rlbot_flat::flat::{ControllerState, GamePacket, InitComplete, InterfaceMessage, PlayerInput};
use serde_json::Value as V;

#[derive(Default, PartialEq, Eq)]
pub enum Wait {
    #[default]
    None,
    Disconnect,
    Frame,
    Broadcast,
}

pub type Args = Vec<(&'static str, V)>;
pub fn arg<'a>(a: &'a Args, n: &str) -> &'a V {
    a.iter()
        .find(|e| e.0 == n)
        .map(|p| &p.1)
        .unwrap_or(&V::Null)
}
pub struct Task {
    pub pc: usize,
    pub hat: usize,
    pub stack: Vec<usize>,
    pub waiting: Wait,
    pub calls: Vec<(usize, Args)>,
    pub loops: std::collections::HashMap<(usize, usize), i64>,
    pub deadline: f64,
    pub awaiting: Vec<usize>,
    pub warps: Vec<bool>,
    pub backedges: Vec<usize>,
}
impl Task {
    fn start(h: usize) -> Self {
        Self {
            pc: h,
            hat: h,
            stack: vec![],
            waiting: Wait::None,
            calls: vec![],
            loops: Default::default(),
            deadline: 0.,
            awaiting: vec![],
            warps: vec![],
            backedges: vec![],
        }
    }
    pub fn branch(&mut self, pc: usize) {
        if pc != 0 {
            self.stack.push(self.pc);
            self.pc = pc;
        }
    }
}
#[derive(Default)]
pub struct Bot {
    pub game: GamePacket,
    pub team: u32,
    pub index: u32,
    pub control: ControllerState,
    pub output: Vec<InterfaceMessage>,
    pub initialized: bool,
    pub closed: bool,
    pub hz: f64,
    pub now: f64,
    pub tasks: Vec<Task>,
    pub hats: Vec<(&'static str, usize)>,
    pub data: std::collections::HashMap<&'static str, V>,
    pub rng: std::cell::Cell<u64>,
    pub spawned: Vec<Task>,
    pub timer: f64,
    pub stopped: bool,
}
impl Bot {
    pub fn new(index: u32, team: u32) -> Self {
        Self {
            index,
            team,
            rng: std::cell::Cell::new(123456789),
            hz: 240.,
            ..Self::default()
        }
    }
    pub fn event(&mut self, name: &str) {
        for &(kind, h) in &self.hats {
            if name == kind && !self.tasks.iter().any(|t| t.hat == h) {
                self.tasks.push(Task::start(h));
            }
        }
    }
    pub fn broadcast(&mut self, t: &mut Task, msg: &str, wait: bool) {
        let kind = format!("msg:{}", msg.to_lowercase());
        for &(name, h) in &self.hats {
            if name == kind {
                self.tasks.retain(|other| other.hat != h);
                self.spawned.push(Task::start(h));
                if wait {
                    t.awaiting.push(h);
                    t.waiting = Wait::Broadcast;
                }
            }
        }
    }

    pub fn ready(&mut self) {
        if !self.initialized {
            self.initialized = true;
            self.output.push(InitComplete::default().into());
        }
    }

    pub fn send(&mut self) {
        self.output.push(
            PlayerInput {
                player_index: self.index,
                controller_state: self.control,
            }
            .into(),
        );
    }
    pub fn frame(&mut self, first: usize) -> Result<()> {
        let mut ready = std::collections::VecDeque::from(self.tasks.split_off(first));
        let mut total = 2_000_000;
        while let Some(mut t) = ready.pop_front() {
            if self.stopped {
                self.tasks.clear();
                self.closed = true;
                break;
            }
            if t.deadline > self.now
                || t.awaiting
                    .iter()
                    .any(|h| self.tasks.iter().chain(ready.iter()).any(|q| q.hat == *h))
            {
                self.tasks.push(t);
                continue;
            }
            t.awaiting.clear();
            if t.waiting == Wait::Disconnect && !self.closed {
                self.tasks.push(t);
                continue;
            }
            t.waiting = Wait::None;
            let mut budget = 1_000_000;
            loop {
                if t.pc == 0 {
                    if t.calls
                        .last()
                        .is_some_and(|(level, _)| *level == t.stack.len())
                    {
                        t.calls.pop();
                        t.warps.pop();
                    }
                    if let Some(back) = t.stack.pop() {
                        t.pc = back;
                        if t.backedges.last() == Some(&(t.stack.len() + 1)) {
                            t.backedges.pop();
                            if !t.warps.contains(&true) {
                                self.tasks.push(t);
                                break;
                            }
                        }
                        continue;
                    } else {
                        break;
                    }
                }
                ensure!(
                    budget > 0 && total > 0,
                    "script execution budget exceeded at {}",
                    t.pc
                );
                budget -= 1;
                total -= 1;
                advance(self, &mut t)?;
                for receiver in self.spawned.drain(..) {
                    ready.retain(|q| q.hat != receiver.hat);
                    ready.push_back(receiver);
                }
                if t.waiting == Wait::Broadcast {
                    ready.push_back(t);
                    break;
                }
                if self.stopped {
                    self.tasks.clear();
                    self.closed = true;
                    return Ok(());
                }
                if t.waiting != Wait::None {
                    self.tasks.push(t);
                    break;
                }
            }
        }
        Ok(())
    }
    pub fn random(&self) -> f64 {
        let mut x = self.rng.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng.set(x);
        (x >> 11) as f64 / 9007199254740992.
    }
    pub fn data_op(&mut self, op: &str, key: &'static str, a: &Args) {
        let v = arg(a, "VALUE");
        let item = arg(a, "ITEM").clone();
        let index = arg(a, "INDEX");
        let rand = if matches!(text(index).as_str(), "random" | "any") {
            self.random()
        } else {
            0.
        };
        let entry = self.data.get_mut(key).expect("compiler resolved slot");
        match op {
            "data_setvariableto" => *entry = v.clone(),
            "data_changevariableby" => *entry = numeric(number(entry) + number(v)),
            _ => {
                let Some(list) = entry.as_array_mut() else {
                    return;
                };
                let at = list_index(
                    index,
                    list.len() + usize::from(op == "data_insertatlist"),
                    rand,
                );
                match op {
                    "data_addtolist" if list.len() < 200000 => list.push(item),
                    "data_deletealloflist" => list.clear(),
                    "data_deleteoflist" if index == "all" => list.clear(),
                    "data_deleteoflist" => {
                        if let Some(i) = at {
                            list.remove(i);
                        }
                    }
                    "data_replaceitemoflist" => {
                        if let Some(i) = at {
                            list[i] = item
                        }
                    }
                    "data_insertatlist" if list.len() < 200000 => {
                        if let Some(i) = at {
                            list.insert(i, item)
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}
pub fn list_index(v: &V, len: usize, r: f64) -> Option<usize> {
    let i = match text(v).as_str() {
        "last" => len,
        "random" | "any" => (r * len as f64) as usize + 1,
        _ => number(v).floor() as usize,
    };
    if i == 0 || i > len { None } else { Some(i - 1) }
}
pub fn contents(list: &V) -> V {
    let values: Vec<_> = list.as_array().unwrap().iter().map(text).collect();
    let glue = if values.iter().all(|s| s.encode_utf16().count() == 1) {
        ""
    } else {
        " "
    };
    V::from(values.join(glue))
}
pub fn text(x: &V) -> String {
    match x {
        V::String(s) => s.clone(),
        V::Null => "".into(),
        V::Number(n) => n.as_f64().unwrap().to_string(),
        _ => x.to_string(),
    }
}
pub fn numeric(n: f64) -> V {
    match n {
        f64::INFINITY => V::from("Infinity"),
        f64::NEG_INFINITY => V::from("-Infinity"),
        _ => V::from(n),
    }
}
pub fn number(x: &V) -> f64 {
    match x {
        V::Bool(b) => *b as u8 as f64,
        V::Number(n) => n.as_f64().unwrap_or(0.),
        _ => text(x).trim().parse().unwrap_or(0.),
    }
}
pub fn truth(x: &V) -> bool {
    !matches!(text(x).to_lowercase().as_str(), "" | "0" | "false")
}
pub fn compare(x: &V, y: &V) -> i8 {
    let a = text(x);
    let b = text(y);
    if let (Ok(l), Ok(r)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        if l < r {
            -1
        } else if l > r {
            1
        } else {
            0
        }
    } else {
        a.to_lowercase().cmp(&b.to_lowercase()) as i8
    }
}

pub fn axis(x: &V) -> f32 {
    let v = number(x);
    if v.is_finite() {
        v.clamp(-1., 1.) as f32
    } else {
        0.
    }
}
pub fn js_bool(v: &V) -> bool {
    match v {
        V::Null => false,
        V::Bool(b) => *b,
        V::Number(_) => number(v) != 0.,
        V::String(s) => !s.is_empty(),
        _ => true,
    }
}
