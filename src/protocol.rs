use std::{net::Ipv4Addr, time::Duration};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use snow::{Builder, HandshakeState, TransportState};
use tokio::{io::AsyncWriteExt, net::TcpStream, time::timeout};
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use zeroize::Zeroizing;

pub const PORT: u16 = 47381;
pub const CAPACITY: usize = 8;
pub const NAME_LIMIT: usize = 32;
pub const TEXT_LIMIT: usize = 2000;
pub const LINE_LIMIT: usize = 24;
pub const HOST: u32 = 1;
const FRAME_LIMIT: usize = 12 * 1024;
const PROTOCOL: &str = "Noise_NKpsk0_25519_ChaChaPoly_BLAKE2s";
const PREFIX: &str = "RLC1-";
const UNAVAILABLE: &str = "Could not prepare a secure room. Try starting a new room.";
const INVALID_INVITE: &str = "Paste the entire current invitation, including RLC1-.";
pub const AUTH_ERROR: &str =
    "Pairing failed. Check the address and ask the host for the current invitation.";
pub const CONNECTION_LOST: &str =
    "The connection was lost. Check your network and rejoin with the current invitation.";
pub const INVALID_PACKET: &str =
    "The other app sent an invalid room update. Rejoin with matching versions.";
pub type Result<T> = std::result::Result<T, &'static str>;

pub fn address(input: &str) -> Result<Ipv4Addr> {
    input
        .trim()
        .parse::<Ipv4Addr>()
        .ok()
        .filter(|ip| (ip.is_private() || ip.is_loopback()) && !matches!(ip.octets()[3], 0 | 255))
        .ok_or("Enter one private IPv4 address, such as 192.168.1.12, or loopback (127.0.0.1).")
}

fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{feff}')
}

pub fn name(input: &str) -> Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.chars().count() > NAME_LIMIT || input.chars().any(invisible) {
        return Err("Choose a display name of 1–32 visible characters on one line.");
    }
    Ok(trimmed.to_owned())
}

pub fn validate_message(input: &str) -> Result<()> {
    if input.trim().is_empty() {
        return Err("Write something before sending.");
    }
    if input.chars().count() > TEXT_LIMIT || input.split('\n').count() > LINE_LIMIT {
        return Err("Use at most 2,000 characters and 24 lines.");
    }
    if input
        .chars()
        .any(|c| !matches!(c, '\n' | '\t') && invisible(c))
    {
        return Err("Remove unsupported control characters.");
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub id: u32,
    pub name: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Refusal {
    Full,
    NameTaken,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Packet {
    Hello(String),
    Welcome { me: u32, people: Vec<Person> },
    Rejected(Refusal),
    Joined(Person),
    Left(u32),
    Say(String),
    Message { from: u32, text: String },
    Heartbeat,
    Leave,
    Closed,
}

pub struct HostKeys {
    private: Zeroizing<Vec<u8>>,
    psk: Zeroizing<[u8; 32]>,
}

pub struct Invitation {
    public: [u8; 32],
    psk: Zeroizing<[u8; 32]>,
}

fn builder() -> Result<Builder<'static>> {
    Builder::new(PROTOCOL.parse().map_err(|_| UNAVAILABLE)?)
        .prologue(b"Rusty Local Network Chatter / 1")
        .map_err(|_| UNAVAILABLE)
}

impl HostKeys {
    pub fn generate(ip: Ipv4Addr) -> Result<(Self, Zeroizing<String>)> {
        let pair = builder()?.generate_keypair().map_err(|_| UNAVAILABLE)?;
        let mut psk = Zeroizing::new([0; 32]);
        getrandom::fill(psk.as_mut()).map_err(|_| UNAVAILABLE)?;
        // One invitation per room: address, Noise responder public key and high-entropy PSK.
        let mut bytes = Zeroizing::new(Vec::with_capacity(68));
        bytes.extend(ip.octets());
        bytes.extend(&pair.public);
        bytes.extend(*psk);
        let mut code = Zeroizing::new(String::with_capacity(96));
        code.push_str(PREFIX);
        URL_SAFE_NO_PAD.encode_string(&*bytes, &mut code);
        Ok((
            Self {
                private: Zeroizing::new(pair.private),
                psk,
            },
            code,
        ))
    }

    pub fn responder(&self) -> Result<HandshakeState> {
        builder()?
            .local_private_key(&self.private)
            .and_then(|b| b.psk(0, &self.psk))
            .and_then(Builder::build_responder)
            .map_err(|_| UNAVAILABLE)
    }
}

impl Invitation {
    pub fn parse(ip: Ipv4Addr, code: &str) -> Result<Self> {
        let data = code
            .trim()
            .strip_prefix(PREFIX)
            .filter(|s| s.len() == 91)
            .ok_or(INVALID_INVITE)?;
        let bytes = Zeroizing::new(URL_SAFE_NO_PAD.decode(data).map_err(|_| INVALID_INVITE)?);
        if bytes.len() != 68 {
            return Err(INVALID_INVITE);
        }
        if bytes[..4] != ip.octets() {
            return Err("This invitation is for a different address. Check both with the host.");
        }
        Ok(Self {
            public: bytes[4..36].try_into().map_err(|_| INVALID_INVITE)?,
            psk: Zeroizing::new(bytes[36..].try_into().map_err(|_| INVALID_INVITE)?),
        })
    }

    pub fn initiator(&self) -> Result<HandshakeState> {
        builder()?
            .remote_public_key(&self.public)
            .and_then(|b| b.psk(0, &self.psk))
            .and_then(Builder::build_initiator)
            .map_err(|_| INVALID_INVITE)
    }
}

pub struct Secure {
    stream: Framed<TcpStream, LengthDelimitedCodec>,
    noise: TransportState,
    buffer: Vec<u8>,
}

impl Secure {
    pub async fn pair(socket: TcpStream, mut handshake: HandshakeState) -> Result<Self> {
        let _ = socket.set_nodelay(true);
        let mut stream = LengthDelimitedCodec::builder()
            .max_frame_length(FRAME_LIMIT)
            .new_framed(socket);
        let mut buffer = vec![0; FRAME_LIMIT];
        while !handshake.is_handshake_finished() {
            if handshake.is_my_turn() {
                let n = handshake
                    .write_message(&[], &mut buffer)
                    .map_err(|_| AUTH_ERROR)?;
                stream.send(&buffer[..n]).await.map_err(|_| AUTH_ERROR)?;
            } else {
                let frame = stream.next().await.and_then(|r| r.ok()).ok_or(AUTH_ERROR)?;
                if handshake
                    .read_message(&frame, &mut buffer)
                    .map_err(|_| AUTH_ERROR)?
                    != 0
                {
                    return Err(AUTH_ERROR);
                }
            }
        }
        Ok(Self {
            stream,
            noise: handshake.into_transport_mode().map_err(|_| AUTH_ERROR)?,
            buffer,
        })
    }

    pub async fn send(&mut self, packet: &Packet) -> Result<()> {
        let plain = serde_json::to_vec(packet).map_err(|_| INVALID_PACKET)?;
        let n = self
            .noise
            .write_message(&plain, &mut self.buffer)
            .map_err(|_| CONNECTION_LOST)?;
        let frame = &self.buffer[..n];
        timeout(Duration::from_secs(2), self.stream.send(frame))
            .await
            .map_err(|_| CONNECTION_LOST)?
            .map_err(|_| CONNECTION_LOST)
    }

    // Half-close and drain in-flight frames so unread data doesn't reset a graceful TCP close.
    pub async fn finish(&mut self, packet: &Packet) -> Result<()> {
        self.send(packet).await?;
        self.stream
            .get_mut()
            .shutdown()
            .await
            .map_err(|_| CONNECTION_LOST)?;
        while let Some(Ok(_)) = self.stream.next().await {}
        Ok(())
    }

    // Framed owns partial reads, so selecting an outgoing message can't lose frame bytes.
    pub async fn receive(&mut self) -> Result<Packet> {
        let frame = self
            .stream
            .next()
            .await
            .and_then(|r| r.ok())
            .ok_or(CONNECTION_LOST)?;
        let n = self
            .noise
            .read_message(&frame, &mut self.buffer)
            .map_err(|_| INVALID_PACKET)?;
        serde_json::from_slice(&self.buffer[..n]).map_err(|_| INVALID_PACKET)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_private_or_loopback_literals() {
        for valid in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.8",
            "172.31.0.8",
            "192.168.1.1",
        ] {
            assert!(address(valid).is_ok());
        }
        for invalid in [
            "",
            "localhost",
            "0.0.0.0",
            "::1",
            "10.1.2.3:80",
            "192.168.0.255",
            "10.0.0.0",
            "169.254.1.1",
            "172.32.1.1",
            "192.0.2.1",
            "224.0.0.1",
            "8.8.8.8",
        ] {
            assert!(address(invalid).is_err());
        }
    }

    #[test]
    fn invite_requires_exact_address_and_complete_pairing_material() {
        let (_, code) = HostKeys::generate(Ipv4Addr::LOCALHOST).unwrap();
        assert!(Invitation::parse(Ipv4Addr::LOCALHOST, &code).is_ok());
        assert!(Invitation::parse(Ipv4Addr::new(127, 0, 0, 2), &code).is_err());
        assert!(Invitation::parse(Ipv4Addr::LOCALHOST, &code[..code.len() - 1]).is_err());
    }

    #[test]
    fn bounded_plain_text_and_names() {
        assert_eq!(name("  Léa  ").unwrap(), "Léa");
        for bad in ["\n", "A\nB", "Ab\u{202e}cd", &"💬".repeat(NAME_LIMIT + 1)] {
            assert!(name(bad).is_err());
        }
        assert!(validate_message(&"💬".repeat(TEXT_LIMIT)).is_ok());
        assert!(validate_message("first\nsecond\tline").is_ok());
        for bad in [
            "  ",
            "a\0b",
            &"a\n".repeat(LINE_LIMIT),
            &"a".repeat(TEXT_LIMIT + 1),
        ] {
            assert!(validate_message(bad).is_err());
        }
    }
}
