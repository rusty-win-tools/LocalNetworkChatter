use std::{
    collections::{BTreeMap, VecDeque},
    io::ErrorKind,
    net::{IpAddr, SocketAddr, SocketAddrV4},
    sync::Arc,
    thread,
    time::Duration,
};

use pulse_ui::{Latest, egui::Context};
use tokio::{
    net::{TcpListener, TcpStream},
    runtime,
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::{Instant, interval_at, timeout},
};

use crate::{
    protocol::{
        AUTH_ERROR, CAPACITY, CONNECTION_LOST, HOST, HostKeys, INVALID_PACKET, Invitation, PORT,
        Packet, Person, Refusal, Result, Secure, address, name, validate_message,
    },
    room::{Room, Stage},
};

const PAIR_TIME: Duration = Duration::from_secs(8);
const GRACE: Duration = Duration::from_millis(500);
const PING: Duration = Duration::from_secs(12);
const WORKER_FAILED: &str = "The chat worker could not continue. Try opening a new room.";

pub struct Plan {
    addr: SocketAddrV4,
    display: String,
    invitation: Option<Invitation>,
}

impl Plan {
    pub fn new(display: &str, host: &str, code: Option<&str>) -> Result<Self> {
        let ip = address(host)?;
        Ok(Self {
            addr: SocketAddrV4::new(ip, PORT),
            display: name(display)?,
            invitation: code.map(|s| Invitation::parse(ip, s)).transpose()?,
        })
    }
}

pub struct Session {
    pub room: Room,
    snapshots: Arc<Latest<Room>>,
    outbound: mpsc::Sender<String>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Session {
    pub fn start(ctx: &Context, plan: Plan) -> Result<Self> {
        let snapshots = Latest::new(ctx);
        let (outbound, messages) = mpsc::channel(1);
        let (stop, stopping) = oneshot::channel();
        let mut driver = Driver {
            room: Room::starting(),
            snapshots: snapshots.clone(),
            messages,
            stopping,
        };
        let thread = thread::Builder::new()
            .name("Room".into())
            .spawn(move || {
                let result = match runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt.block_on(driver.run(plan)),
                    Err(_) => Err(WORKER_FAILED),
                };
                driver.room.ended(result);
                driver.publish();
            })
            .map_err(|_| WORKER_FAILED)?;
        Ok(Self {
            room: Room::starting(),
            snapshots,
            outbound,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn poll(&mut self) {
        if let Some(room) = self.snapshots.take() {
            self.room = room;
        }
        if self.thread.as_ref().is_some_and(|t| t.is_finished()) {
            let _ = self.thread.take().unwrap().join();
            if let Some(room) = self.snapshots.take() {
                self.room = room;
            }
            if !matches!(self.room.stage, Stage::Ended { .. }) {
                self.room.ended(Err(WORKER_FAILED));
            }
        }
    }

    pub fn send(&self, text: String) -> Result<()> {
        validate_message(&text)?;
        if self.room.people.len() < 2 || self.stop.is_none() {
            return Err("Wait until someone else is in the room.");
        }
        self.outbound
            .try_send(text)
            .map_err(|_| "Not sent. Check the connection and retry.")
    }

    pub fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Driver {
    room: Room,
    snapshots: Arc<Latest<Room>>,
    messages: mpsc::Receiver<String>,
    stopping: oneshot::Receiver<()>,
}

impl Driver {
    fn publish(&self) {
        self.snapshots.post(self.room.clone());
    }

    async fn run(&mut self, plan: Plan) -> Result<&'static str> {
        if let Some(invitation) = plan.invitation {
            self.join(plan.addr, plan.display, invitation).await
        } else {
            self.host(plan.addr, plan.display).await
        }
    }

    async fn join(
        &mut self,
        addr: SocketAddrV4,
        display: String,
        invitation: Invitation,
    ) -> Result<&'static str> {
        let connect = async {
            let socket = TcpStream::connect(addr).await
                .map_err(|_| "No room answered. Check that the host is listening at this address on your LAN.")?;
            let mut link = Secure::pair(socket, invitation.initiator()?).await?;
            link.send(&Packet::Hello(display.clone())).await?;
            let reply = link.receive().await?;
            Result::Ok((link, reply))
        };
        let (mut link, reply) = tokio::select! {
            _ = &mut self.stopping => return Ok("Joining canceled."),
            result = timeout(PAIR_TIME, connect) =>
                result.map_err(|_| "Joining timed out. Check the room, LAN and Windows firewall settings.")??,
        };
        match reply {
            Packet::Welcome { me, people } => self.room.welcome(addr, me, &display, people)?,
            Packet::Rejected(Refusal::NameTaken) => {
                return Err("This name is in use. Choose another display name.");
            }
            Packet::Rejected(Refusal::Full) => {
                return Err("This room is full. Ask the host to make space.");
            }
            _ => return Err(AUTH_ERROR),
        }
        self.publish();
        let mut pulse = interval_at(Instant::now() + PING, PING);
        let mut seen = Instant::now();
        let mut pending: Option<String> = None;
        let mut confirm_by = Instant::now();
        loop {
            tokio::select! {
                _ = &mut self.stopping => {
                    let _ = timeout(GRACE, link.finish(&Packet::Leave)).await;
                    return Ok("You left the room.");
                }
                _ = tokio::time::sleep_until(confirm_by), if pending.is_some() => {
                    return Err("The host didn't confirm the message. It may already have arrived.");
                }
                message = self.messages.recv(), if pending.is_none() => {
                    let Some(text) = message else { return Ok("You left the room."); };
                    let packet = Packet::Say(text.clone());
                    link.send(&packet).await?;
                    pending = Some(text);
                    confirm_by = Instant::now() + PING;
                }
                packet = link.receive() => {
                    seen = Instant::now();
                    match packet? {
                        Packet::Joined(person) => self.room.arrived(person)?,
                        Packet::Left(id) => self.room.departed(id)?,
                        Packet::Message { from, text } => {
                            if from == self.room.me && pending.take().as_ref() != Some(&text) {
                                return Err(INVALID_PACKET);
                            }
                            self.room.message(from, text)?;
                        }
                        Packet::Closed => return Ok("The host stopped the room."),
                        Packet::Heartbeat => continue,
                        _ => return Err(INVALID_PACKET),
                    }
                    self.publish();
                }
                _ = pulse.tick() => {
                    if seen.elapsed() >= PING * 3 {
                        return Err(CONNECTION_LOST);
                    }
                    link.send(&Packet::Heartbeat).await?;
                }
            }
        }
    }

    async fn host(&mut self, addr: SocketAddrV4, display: String) -> Result<&'static str> {
        let (keys, code) = HostKeys::generate(*addr.ip())?;
        let keys = Arc::new(keys);
        let listener = TcpListener::bind(addr).await.map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => {
                "This address is busy. Stop the existing room and retry."
            }
            std::io::ErrorKind::AddrNotAvailable => {
                "This isn't an address on this PC. Check your IPv4 address in Windows Settings."
            }
            _ => "Could not start a room. Check this PC’s IPv4 address and network permissions.",
        })?;
        let SocketAddr::V4(local) = listener.local_addr().map_err(|_| WORKER_FAILED)? else {
            return Err(WORKER_FAILED);
        };
        self.room.hosting(local, code, display);
        self.publish();
        let (send, mut events) = mpsc::channel(64);
        let mut workers = JoinSet::new();
        let mut guests = Guests::default();
        let mut next_id = HOST;
        loop {
            tokio::select! {
                _ = &mut self.stopping => break,
                socket = listener.accept() => {
                    let (socket, remote) = match socket {
                        Ok(connection) => connection,
                        Err(e) if matches!(e.kind(), ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset | ErrorKind::Interrupted) => continue,
                        Err(_) => return Err("The room stopped accepting connections. Restart it to continue."),
                    };
                    let IpAddr::V4(ip) = remote.ip() else { continue; };
                    if !(ip.is_private() || ip.is_loopback()) || workers.len() >= CAPACITY + 4 {
                        continue;
                    }
                    next_id = next_id.checked_add(1).ok_or(WORKER_FAILED)?;
                    let id = next_id;
                    let tx = send.clone();
                    let keys = keys.clone();
                    workers.spawn(async move {
                        let _ = serve_guest(socket, id, keys, tx).await;
                        id
                    });
                    continue;
                }
                event = events.recv() => {
                    if let Some(event) = event {
                        guests.handle(&mut self.room, event)?;
                    }
                }
                done = workers.join_next(), if !workers.is_empty() => {
                    let id = done.ok_or(WORKER_FAILED)?.map_err(|_| WORKER_FAILED)?;
                    if guests.0.remove(&id).is_none() {
                        continue;
                    }
                    self.room.departed(id)?;
                    guests.broadcast(&mut self.room, Packet::Left(id))?;
                }
                text = self.messages.recv() => {
                    let Some(text) = text else { break; };
                    guests.broadcast(&mut self.room, Packet::Message { from: HOST, text: text.clone() })?;
                    if guests.0.is_empty() {
                        self.room.declined += 1;
                    } else {
                        self.room.message(HOST, text)?;
                    }
                }
            }
            self.publish();
        }
        drop(listener);
        for (_, tx) in guests.0 {
            let _ = tx.try_send(Packet::Closed);
        }
        let _ = timeout(GRACE, async {
            while workers.join_next().await.is_some() {}
        })
        .await;
        Ok("You stopped the room. The invitation has expired.")
    }
}

enum Event {
    Arrival(Person, mpsc::Sender<Packet>),
    Said(u32, String),
}

#[derive(Default)]
struct Guests(BTreeMap<u32, mpsc::Sender<Packet>>);

impl Guests {
    fn handle(&mut self, room: &mut Room, event: Event) -> Result<()> {
        match event {
            Event::Arrival(person, tx) => {
                if tx.is_closed() {
                    return Ok(());
                }
                if room.people.len() >= CAPACITY {
                    let _ = tx.try_send(Packet::Rejected(Refusal::Full));
                } else if room.arrived(person.clone()).is_err() {
                    let _ = tx.try_send(Packet::Rejected(Refusal::NameTaken));
                } else {
                    let id = person.id;
                    let _ = tx.try_send(Packet::Welcome {
                        me: id,
                        people: room.people.clone(),
                    });
                    self.0.insert(id, tx);
                    self.broadcast(room, Packet::Joined(person))?;
                }
            }
            Event::Said(from, text) if self.0.contains_key(&from) => {
                room.message(from, text.clone())?;
                self.broadcast(room, Packet::Message { from, text })?;
            }
            Event::Said(_, _) => {}
        }
        Ok(())
    }

    // A slow reader cannot stall everyone or keep an unbounded message backlog.
    fn broadcast(&mut self, room: &mut Room, packet: Packet) -> Result<()> {
        let mut updates = VecDeque::from([packet]);
        while let Some(update) = updates.pop_front() {
            let mut lost = Vec::new();
            self.0.retain(|&id, tx| {
                if matches!(&update, Packet::Joined(p) if p.id == id)
                    || tx.try_send(update.clone()).is_ok()
                {
                    true
                } else {
                    lost.push(id);
                    false
                }
            });
            for id in lost {
                room.departed(id)?;
                updates.push_back(Packet::Left(id));
            }
        }
        Ok(())
    }
}

async fn serve_guest(
    socket: TcpStream,
    id: u32,
    keys: Arc<HostKeys>,
    events: mpsc::Sender<Event>,
) -> Result<()> {
    let (mut link, display) = timeout(PAIR_TIME, async {
        let mut link = Secure::pair(socket, keys.responder()?).await?;
        let Packet::Hello(display) = link.receive().await? else {
            return Err(INVALID_PACKET);
        };
        Ok((link, name(&display)?))
    })
    .await
    .map_err(|_| AUTH_ERROR)??;
    let (tx, mut outgoing) = mpsc::channel(32);
    events
        .try_send(Event::Arrival(Person { id, name: display }, tx))
        .map_err(|_| CONNECTION_LOST)?;
    let mut pulse = interval_at(Instant::now() + PING, PING);
    let mut seen = Instant::now();
    loop {
        tokio::select! {
            update = outgoing.recv() => {
                let Some(packet) = update else { return Ok(()); };
                if matches!(packet, Packet::Rejected(_) | Packet::Closed) {
                    let _ = timeout(GRACE, link.finish(&packet)).await;
                    return Ok(());
                }
                link.send(&packet).await?;
            }
            packet = link.receive() => {
                seen = Instant::now();
                match packet? {
                    Packet::Leave => return Ok(()),
                    Packet::Heartbeat => {}
                    Packet::Say(text) => {
                        validate_message(&text)?;
                        events.try_send(Event::Said(id, text)).map_err(|_| CONNECTION_LOST)?;
                    }
                    _ => return Err(INVALID_PACKET),
                }
            }
            _ = pulse.tick() => {
                if seen.elapsed() >= PING * 3 {
                    return Err(CONNECTION_LOST);
                }
                link.send(&Packet::Heartbeat).await?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[track_caller]
    fn wait(session: &mut Session, done: impl Fn(&Room) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            session.poll();
            if done(&session.room) {
                return;
            }
            if let Stage::Ended { reason, .. } = session.room.stage {
                panic!("Unexpected end: {reason}");
            }
            assert!(
                Instant::now() < deadline,
                "Loopback room timed out: {} people, {} lines, {} confirmed",
                session.room.people.len(),
                session.room.lines.len(),
                session.room.acknowledged
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn host(ctx: &Context) -> (Session, SocketAddrV4, String) {
        let mut plan = Plan::new("Robin", "127.0.0.1", None).unwrap();
        plan.addr.set_port(0);
        let mut host = Session::start(ctx, plan).unwrap();
        wait(&mut host, |r| matches!(r.stage, Stage::Hosting { .. }));
        let Stage::Hosting { addr, invitation } = &host.room.stage else {
            unreachable!()
        };
        let pair = (*addr, invitation.as_str().to_owned());
        (host, pair.0, pair.1)
    }

    fn join(ctx: &Context, addr: SocketAddrV4, display: &str, code: &str) -> Session {
        assert_eq!(*addr.ip(), Ipv4Addr::LOCALHOST);
        let mut plan = Plan::new(display, "127.0.0.1", Some(code)).unwrap();
        plan.addr = addr;
        Session::start(ctx, plan).unwrap()
    }

    #[test]
    fn loopback_authentication_messages_membership_and_graceful_shutdown() {
        let ctx = Context::default();
        let (mut server, addr, code) = host(&ctx);
        let mut guest = join(&ctx, addr, "Zoë", &code);
        wait(&mut guest, |r| r.people.len() == 2);
        wait(&mut server, |r| r.people.len() == 2);
        guest.send("Morning!\nTea? ☕".into()).unwrap();
        wait(&mut guest, |r| r.acknowledged == 1);
        wait(&mut server, |r| {
            r.lines
                .back()
                .is_some_and(|l| l.text == "Morning!\nTea? ☕")
        });
        let received = server.room.lines.back().unwrap();
        assert_eq!(received.author.as_ref().unwrap().name, "Zoë");
        assert!(!received.time.is_empty());

        let mut third = join(&ctx, addr, "River", &code);
        wait(&mut third, |r| r.people.len() == 3);
        wait(&mut guest, |r| r.people.len() == 3);
        assert!(!third.room.lines.iter().any(|l| l.text.contains("Tea")));
        server.send("Yes please".into()).unwrap();
        wait(&mut third, |r| {
            r.lines.back().is_some_and(|l| l.text == "Yes please")
        });
        wait(&mut guest, |r| {
            r.lines.back().is_some_and(|l| l.text == "Yes please")
        });
        third.send("Coffee for me".into()).unwrap();
        wait(&mut third, |r| r.acknowledged == 1);
        wait(&mut guest, |r| {
            r.lines.back().is_some_and(|l| l.text == "Coffee for me")
        });
        third.stop();
        wait(&mut third, |r| {
            matches!(r.stage, Stage::Ended { problem: false, .. })
        });
        wait(&mut server, |r| {
            r.people.len() == 2 && r.lines.back().is_some_and(|l| l.text == "River left.")
        });
        wait(&mut guest, |r| {
            r.people.len() == 2 && r.lines.back().is_some_and(|l| l.text == "River left.")
        });
        server.stop();
        wait(&mut guest, |r| {
            matches!(r.stage, Stage::Ended { problem: false, .. })
        });
        wait(&mut server, |r| {
            matches!(r.stage, Stage::Ended { problem: false, .. })
        });
        assert!(server.room.people.is_empty() && guest.room.people.is_empty());
    }

    #[test]
    fn loopback_wrong_invitation_and_duplicate_name_cannot_enter() {
        let ctx = Context::default();
        let (mut server, addr, code) = host(&ctx);
        let (_, other) = HostKeys::generate(Ipv4Addr::LOCALHOST).unwrap();
        let mut wrong = join(&ctx, addr, "Alex", &other);
        wait(&mut wrong, |r| {
            matches!(r.stage, Stage::Ended { problem: true, .. })
        });
        let mut duplicate = join(&ctx, addr, "rObIn", &code);
        wait(&mut duplicate, |r| {
            matches!(r.stage, Stage::Ended { problem: true, .. })
        });
        assert!(
            matches!(duplicate.room.stage, Stage::Ended { reason, .. } if reason.contains("name"))
        );
        server.poll();
        assert_eq!(server.room.people.len(), 1);
        assert!(server.room.lines.is_empty());
        assert!(server.send("No recipients".into()).is_err());
    }

    #[test]
    fn a_full_outbox_drops_only_the_slow_reader() {
        let mut guests = Guests::default();
        let mut room = Room::starting();
        room.hosting(
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            Default::default(),
            "Robin".into(),
        );
        let (slow, _slow_rx) = mpsc::channel(1);
        let (fast, mut fast_rx) = mpsc::channel(5);
        guests
            .handle(
                &mut room,
                Event::Arrival(
                    Person {
                        id: 2,
                        name: "Lee".into(),
                    },
                    slow,
                ),
            )
            .unwrap();
        guests
            .handle(
                &mut room,
                Event::Arrival(
                    Person {
                        id: 3,
                        name: "Jo".into(),
                    },
                    fast,
                ),
            )
            .unwrap();
        assert_eq!(room.people.len(), 2);
        assert!(matches!(
            fast_rx.try_recv(),
            Ok(Packet::Welcome { me: 3, .. })
        ));
        assert!(matches!(fast_rx.try_recv(), Ok(Packet::Left(2))));
        guests
            .handle(&mut room, Event::Said(3, "Hello".into()))
            .unwrap();
        assert!(matches!(
            fast_rx.try_recv(),
            Ok(Packet::Message { from: 3, .. })
        ));
    }
}
