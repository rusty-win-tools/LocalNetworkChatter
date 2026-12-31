use anyhow::{Context, Result, bail, ensure};
use rusty_localnetworkchatter_engine::{
    network::{Plan, Session},
    protocol::{HOST, validate_message},
    room::{Line, Room, Stage},
};
use serde_json::{Value, json};
use std::{
    fs::File,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

#[derive(Default)]
pub struct Engine {
    session: Option<Session>,
    room_lock: Option<File>,
    revision: Arc<AtomicU64>,
    generation: u64,
    pending: Option<(u64, u64)>,
    unconfirmed: bool,
    stopping: bool,
    tail: Option<Arc<Line>>,
    last_id: u64,
}

fn text<'a>(request: &'a Value, name: &str) -> Result<&'a str> {
    request[name]
        .as_str()
        .with_context(|| format!("Missing {name}."))
}

fn plan(request: &Value) -> Result<Plan> {
    let invitation = match text(request, "op")? {
        "host" => None,
        "join" => Some(text(request, "invitation")?),
        _ => bail!("Choose host or join."),
    };
    Plan::new(
        text(request, "name")?,
        text(request, "address")?,
        invitation,
    )
    .map_err(anyhow::Error::msg)
}

fn draft(value: &str) -> Result<String> {
    let message = value.replace("\r\n", "\n").replace('\r', "\n");
    validate_message(&message).map_err(anyhow::Error::msg)?;
    Ok(message)
}

fn still_pending(pending: Option<(u64, u64)>, room: &Room) -> bool {
    pending == Some((room.acknowledged, room.declined))
}

fn check_people(room: &Room, people: &Value) -> Result<()> {
    ensure!(
        matches!(room.stage, Stage::Hosting { .. } | Stage::Joined(_))
            && *people == json!(room.people),
        "The room changed. Check the people list before sending. Your draft is still here."
    );
    Ok(())
}

fn invite(room: &Room) -> Result<Value> {
    let Stage::Hosting { invitation, .. } = &room.stage else {
        bail!("Only the host of a live room can share an invitation.");
    };
    Ok(json!(invitation.as_str()))
}

fn snapshot(room: &Room, last_id: u64, since: u64) -> Value {
    let (stage, address, reason, problem) = match &room.stage {
        Stage::Starting => ("starting", None, "", false),
        Stage::Hosting { addr, .. } => ("hosting", Some(addr.ip()), "", false),
        Stage::Joined(addr) => ("joined", Some(addr.ip()), "", false),
        Stage::Ended { reason, problem } => ("ended", None, *reason, *problem),
    };
    let first = last_id + 1 - room.lines.len() as u64;
    let events = room
        .lines
        .iter()
        .enumerate()
        .filter(|(index, _)| first + *index as u64 > since)
        .map(|(index, line)| {
            json!({
                "id":first+index as u64,"time":line.time,"text":line.text,
                "author":line.author.as_ref().map(|person|&person.name),
                "mine":line.author.as_ref().is_some_and(|person|person.id==room.me),
                "host":line.author.as_ref().is_some_and(|person|person.id==HOST)
            })
        })
        .collect::<Vec<_>>();
    json!({
        "stage":stage,"address":address,"reason":reason,"problem":problem,
        "me":room.me,"people":room.people,"events":events,"omitted":room.omitted,
        "ack":room.acknowledged,"declined":room.declined,"first":first,"last":last_id
    })
}

impl Engine {
    fn changed(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    fn update(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        let ended = matches!(session.room.stage, Stage::Ended { .. });
        session.poll();
        let room = &session.room;
        if !still_pending(self.pending, room) {
            self.pending = None;
        }
        if let Some(newest) = room.lines.back()
            && self
                .tail
                .as_ref()
                .is_none_or(|tail| !Arc::ptr_eq(tail, newest))
        {
            let fresh = room
                .lines
                .iter()
                .rev()
                .take_while(|entry| {
                    self.tail
                        .as_ref()
                        .is_none_or(|tail| !Arc::ptr_eq(tail, entry))
                })
                .count();
            self.last_id += fresh as u64;
            self.tail = Some(newest.clone());
        }
        if !ended && matches!(room.stage, Stage::Ended { .. }) {
            self.unconfirmed = self.pending.take().is_some();
            self.stopping = false;
            self.room_lock = None;
            self.changed();
        }
    }

    fn start(&mut self, r: &Value) -> Result<()> {
        ensure!(
            self.session.is_none(),
            "Clear the previous room before starting again."
        );
        let plan = plan(r)?;
        ensure!(
            r["confirmed"] == true,
            "Confirm this room connection first."
        );
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(crate::data_dir()?.join("room.lock"))?;
        lock.try_lock()
            .context("Another preview window has an active room.")?;
        let session = Session::start(&self.revision, plan).map_err(anyhow::Error::msg)?;
        self.room_lock = Some(lock);
        self.session = Some(session);
        self.generation += 1;
        self.changed();
        Ok(())
    }

    pub fn handle(&mut self, r: &Value) -> Result<Value> {
        self.update();
        match text(r, "op")? {
            "poll" => {
                let revision = self.revision.load(Ordering::Relaxed);
                if r["revision"] == revision && r["generation"] == self.generation {
                    return Ok(Value::Null);
                }
                let Some(session) = &self.session else {
                    return Ok(json!({"stage":"idle"}));
                };
                let since = if r["generation"] == self.generation {
                    r["since"].as_u64().unwrap_or_default()
                } else {
                    0
                };
                let mut value = snapshot(&session.room, self.last_id, since);
                value["pending"] = json!(self.pending.is_some());
                value["unconfirmed"] = json!(self.unconfirmed);
                value["stopping"] = json!(self.stopping);
                value["generation"] = json!(self.generation);
                value["revision"] = json!(revision);
                return Ok(value);
            }
            "host" | "join" => self.start(r)?,
            op => {
                let session = self
                    .session
                    .as_mut()
                    .filter(|_| r["generation"] == self.generation)
                    .context("That room is no longer available.")?;
                ensure!(!self.stopping, "Disconnecting. Please wait.");
                let room = &session.room;
                match op {
                    "invite" => return invite(room),
                    "send" => {
                        check_people(room, &r["people"])?;
                        ensure!(
                            self.pending.is_none(),
                            "Wait for the previous message to be confirmed."
                        );
                        ensure!(
                            r["ack"] == room.acknowledged,
                            "A message was already confirmed. Check the chat."
                        );
                        session
                            .send(draft(text(r, "message")?)?)
                            .map_err(anyhow::Error::msg)?;
                        self.pending = Some((room.acknowledged, room.declined));
                    }
                    "stop" => {
                        ensure!(
                            !matches!(room.stage, Stage::Ended { .. }),
                            "This room has ended."
                        );
                        session.stop();
                        self.stopping = true;
                    }
                    "clear" => {
                        ensure!(
                            matches!(room.stage, Stage::Ended { .. }),
                            "Disconnect before clearing the room."
                        );
                        self.session = None;
                        self.unconfirmed = false;
                        self.tail = None;
                        self.last_id = 0;
                    }
                    _ => bail!("Unknown room command."),
                }
                self.changed();
            }
        }
        Ok(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_localnetworkchatter_engine::protocol::Person;
    use zeroize::Zeroizing;

    #[test]
    fn missing_or_invalid_pairing_material_never_starts_a_room() {
        let mut app = Engine::default();
        for r in [
            json!({"op":"join","name":"A","address":"127.0.0.1"}),
            json!({"op":"join","name":"A","address":"127.0.0.1","invitation":"not-a-code"}),
            json!({"op":"host","name":"A","address":"203.0.113.10"}),
        ] {
            assert!(app.handle(&r).is_err());
            assert!(app.session.is_none());
        }
    }

    #[test]
    fn notifications_exclude_invitation_and_only_append_unseen_lines() {
        let mut room = Room::starting();
        room.hosting(
            "127.0.0.1:47381".parse().unwrap(),
            Zeroizing::new("test-marker".into()),
            "A".into(),
        );
        room.arrived(Person {
            id: 2,
            name: "B".into(),
        })
        .unwrap();
        room.message(HOST, "Synthetic".into()).unwrap();
        let update = snapshot(&room, 2, 1);
        assert!(!update.to_string().contains("test-marker"));
        assert_eq!(update["events"].as_array().unwrap().len(), 1);
        assert_eq!(update["events"][0]["mine"], true);
        assert_eq!(update["ack"], 1);
        room.ended(Ok("Closed"));
        assert!(invite(&room).is_err());
    }

    #[test]
    fn windows_line_endings_are_normalized_before_enforcing_room_limits() {
        assert_eq!(draft("A\r\nB\rC").unwrap(), "A\nB\nC");
        assert!(draft(&"line\r\n".repeat(24)).is_err());
        assert!(draft(" \r\n ").is_err());
        assert!(draft("x\u{202e}y").is_err());
    }

    #[test]
    fn only_a_matching_receipt_or_decline_clears_a_pending_draft() {
        let mut room = Room::starting();
        room.hosting(
            "127.0.0.1:47381".parse().unwrap(),
            Zeroizing::new(String::new()),
            "A".into(),
        );
        room.arrived(Person {
            id: 2,
            name: "B".into(),
        })
        .unwrap();
        let pending = Some((0, 0));
        room.message(2, "Guest".into()).unwrap();
        assert!(still_pending(pending, &room));
        let mut disconnected = room.clone();
        disconnected.ended(Err("Stopped"));
        assert!(still_pending(pending, &disconnected));
        room.message(HOST, "Host".into()).unwrap();
        assert!(!still_pending(pending, &room));
        disconnected.declined += 1;
        assert!(!still_pending(pending, &disconnected));
    }

    #[test]
    fn a_changed_participant_list_requires_a_fresh_send() {
        let mut room = Room::starting();
        room.hosting(
            "127.0.0.1:47381".parse().unwrap(),
            Zeroizing::new(String::new()),
            "First".into(),
        );
        let old = json!(room.people);
        room.arrived(Person {
            id: 2,
            name: "Second".into(),
        })
        .unwrap();
        assert!(check_people(&room, &old).is_err());
        assert!(check_people(&room, &json!(room.people)).is_ok());
        room.ended(Ok("Closed"));
        assert!(check_people(&room, &json!([])).is_err());
    }

    #[test]
    fn history_rollover_keeps_only_recent_unseen_events() {
        let mut room = Room::starting();
        room.hosting(
            "127.0.0.1:47381".parse().unwrap(),
            Zeroizing::new(String::new()),
            "A".into(),
        );
        for i in 1..=203 {
            room.message(HOST, format!("Item {i}")).unwrap();
        }
        let page = snapshot(&room, 203, 201);
        assert_eq!(page["first"], 4);
        assert_eq!(page["omitted"], true);
        assert_eq!(page["events"].as_array().unwrap().len(), 2);
        assert_eq!(page["events"][0]["text"], "Item 202");
    }
}
