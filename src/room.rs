use std::{collections::VecDeque, net::SocketAddrV4, sync::Arc};

use chrono::Local;
use zeroize::Zeroizing;

use crate::protocol::{CAPACITY, HOST, INVALID_PACKET, Person, Result, name, validate_message};

pub const HISTORY: usize = 200;

#[derive(Clone)]
pub enum Stage {
    Starting,
    Hosting {
        addr: SocketAddrV4,
        invitation: Arc<Zeroizing<String>>,
    },
    Joined(SocketAddrV4),
    Ended {
        reason: &'static str,
        problem: bool,
    },
}

pub struct Line {
    pub author: Option<Person>,
    pub text: String,
    pub time: String,
}

#[derive(Clone)]
pub struct Room {
    pub stage: Stage,
    pub me: u32,
    pub people: Vec<Person>,
    pub lines: VecDeque<Arc<Line>>,
    pub omitted: bool,
    pub acknowledged: u64,
    pub declined: u64,
}

impl Room {
    pub fn starting() -> Self {
        Self {
            stage: Stage::Starting,
            me: 0,
            people: Vec::new(),
            lines: VecDeque::new(),
            omitted: false,
            acknowledged: 0,
            declined: 0,
        }
    }

    pub fn hosting(&mut self, addr: SocketAddrV4, invitation: Zeroizing<String>, name: String) {
        self.stage = Stage::Hosting {
            addr,
            invitation: Arc::new(invitation),
        };
        self.me = HOST;
        self.people.push(Person { id: HOST, name });
    }

    pub fn welcome(
        &mut self,
        addr: SocketAddrV4,
        me: u32,
        expected: &str,
        people: Vec<Person>,
    ) -> Result<()> {
        if people.first().is_none_or(|p| p.id != HOST)
            || me <= HOST
            || !people.iter().any(|p| p.id == me && p.name == expected)
            || people.len() > CAPACITY
        {
            return Err(INVALID_PACKET);
        }
        for person in people {
            self.check_new(&person)?;
            self.people.push(person);
        }
        self.stage = Stage::Joined(addr);
        self.me = me;
        self.push(None, "You joined the room.".to_owned());
        Ok(())
    }

    fn check_new(&self, person: &Person) -> Result<()> {
        if person.id == 0
            || self.people.len() >= CAPACITY
            || name(&person.name).as_ref() != Ok(&person.name)
            || self
                .people
                .iter()
                .any(|p| p.id == person.id || p.name.to_lowercase() == person.name.to_lowercase())
        {
            return Err(INVALID_PACKET);
        }
        Ok(())
    }

    pub fn arrived(&mut self, person: Person) -> Result<()> {
        self.check_new(&person)?;
        self.push(None, format!("{} joined.", person.name));
        self.people.push(person);
        Ok(())
    }

    pub fn departed(&mut self, id: u32) -> Result<()> {
        if id == self.me || id == HOST {
            return Err(INVALID_PACKET);
        }
        let index = self
            .people
            .iter()
            .position(|p| p.id == id)
            .ok_or(INVALID_PACKET)?;
        let person = self.people.remove(index);
        self.push(None, format!("{} left.", person.name));
        Ok(())
    }

    pub fn message(&mut self, from: u32, text: String) -> Result<()> {
        validate_message(&text).map_err(|_| INVALID_PACKET)?;
        let author = self
            .people
            .iter()
            .find(|p| p.id == from)
            .ok_or(INVALID_PACKET)?
            .clone();
        if from == self.me {
            self.acknowledged += 1;
        }
        self.push(Some(author), text);
        Ok(())
    }

    pub fn ended(&mut self, status: Result<&'static str>) {
        let problem = status.is_err();
        let reason = status.unwrap_or_else(|reason| reason);
        self.stage = Stage::Ended { reason, problem };
        self.people.clear();
    }

    fn push(&mut self, author: Option<Person>, text: String) {
        if self.lines.len() == HISTORY {
            self.lines.pop_front();
            self.omitted = true;
        }
        self.lines.push_back(Arc::new(Line {
            author,
            text,
            time: Local::now().format("%b %d · %H:%M:%S").to_string(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn person(id: u32, name: &str) -> Person {
        Person {
            id,
            name: name.into(),
        }
    }

    #[test]
    fn rejects_spoofed_members_and_keeps_recent_history() {
        let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 1);
        let people = vec![person(HOST, "Jess"), person(2, "Ren")];
        let mut room = Room::starting();
        room.welcome(addr, 2, "Ren", people).unwrap();
        assert!(room.arrived(person(3, "JESS")).is_err());
        assert!(room.arrived(person(2, "Lee")).is_err());
        assert!(room.departed(HOST).is_err());
        assert!(room.message(4, "ghost".into()).is_err());
        room.arrived(person(3, "Lee")).unwrap();
        for n in 0..HISTORY {
            room.message(3, format!("line {n}")).unwrap();
        }
        room.departed(3).unwrap();
        assert!(room.omitted);
        assert_eq!(room.lines.len(), HISTORY);
        assert_eq!(room.lines[0].text, "line 1");
        assert_eq!(room.lines[0].author.as_ref().unwrap().name, "Lee");
        assert!(room.message(3, "gone".into()).is_err());
    }
}
