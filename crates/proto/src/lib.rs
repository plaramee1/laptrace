//! Wire format between `laptrace-bridge` (inside the game's Wine session) and
//! `laptrace-server` (native Linux). The bridge stays dumb: it forwards raw
//! shared-memory pages, and the server owns every per-game layout.
//!
//! Packet = 16-byte header + raw page bytes, all little-endian:
//! `b"LPTR"` | version u8 | game u8 | page u8 | bridge u8 | seq u32 | len u32
//!
//! The `bridge` byte was reserved (always 0) before bridge versions existed, so
//! an old bridge still decodes and simply reports version 0.

pub const MAGIC: [u8; 4] = *b"LPTR";
pub const VERSION: u8 = 1;
/// Version of the bridge build, sent in every packet's fourth header byte. Bump
/// it whenever the bridge changes in a way the server must know about (new
/// pages, new behaviour), and the server warns when the running bridge is older.
pub const BRIDGE_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 16;
/// Largest page the bridge forwards (the cars page is ~11 KB, AC EVO's graphics
/// page 4.9 KB, other Kunos pages under 2 KB).
pub const MAX_PAGE: usize = 16384;
/// Where the bridge sends and the server listens.
pub const DEFAULT_UDP_PORT: u16 = 8421;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Game {
    Ac = 1,
    Acc = 2,
    Evo = 3,
    /// Assetto Corsa Rally (docs/ac-rally.md): `acpmf_*` names, ACC-shaped pages.
    Rally = 4,
}

impl Game {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Ac),
            2 => Some(Self::Acc),
            3 => Some(Self::Evo),
            4 => Some(Self::Rally),
            _ => None,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "ac" => Some(Self::Ac),
            "acc" => Some(Self::Acc),
            "evo" | "acevo" => Some(Self::Evo),
            "rally" | "acr" => Some(Self::Rally),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ac => "ac",
            Self::Acc => "acc",
            Self::Evo => "evo",
            Self::Rally => "rally",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Page {
    Physics = 1,
    Graphics = 2,
    Static = 3,
    /// Every car on track, written by the laptrace CSP Lua app (AC only).
    Cars = 4,
    /// The player's setup and in-car settings, written by the laptrace CSP app (AC only).
    Setup = 5,
}

impl Page {
    pub const ALL: [Page; 5] = [Page::Physics, Page::Graphics, Page::Static, Page::Cars, Page::Setup];

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Physics),
            2 => Some(Self::Graphics),
            3 => Some(Self::Static),
            4 => Some(Self::Cars),
            5 => Some(Self::Setup),
            _ => None,
        }
    }

    /// The shared-memory section name. AC, ACC and AC Rally use `acpmf_*`; AC EVO renamed
    /// its pages to `acevo_pmf_*` (EVO shared-memory docs, Steam guide 3707421508).
    pub fn mapping_name(self, game: Game) -> &'static str {
        match (self, game) {
            (Self::Physics, Game::Evo) => "Local\\acevo_pmf_physics",
            (Self::Graphics, Game::Evo) => "Local\\acevo_pmf_graphics",
            (Self::Static, Game::Evo) => "Local\\acevo_pmf_static",
            (Self::Physics, _) => "Local\\acpmf_physics",
            (Self::Graphics, _) => "Local\\acpmf_graphics",
            (Self::Static, _) => "Local\\acpmf_static",
            (Self::Cars, _) => "Local\\laptrace_cars",
            (Self::Setup, _) => "Local\\laptrace_setup",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub game: Game,
    pub page: Page,
    pub seq: u32,
    pub len: u32,
    /// The sending bridge's [`BRIDGE_VERSION`]; 0 = a bridge from before versions.
    pub bridge: u8,
}

pub fn encode(game: Game, page: Page, seq: u32, payload: &[u8], out: &mut Vec<u8>) {
    encode_as(BRIDGE_VERSION, game, page, seq, payload, out)
}

/// [`encode`] with an explicit bridge version (tests and fake feeds).
pub fn encode_as(bridge: u8, game: Game, page: Page, seq: u32, payload: &[u8], out: &mut Vec<u8>) {
    let payload = &payload[..payload.len().min(MAX_PAGE)];
    out.clear();
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&[VERSION, game as u8, page as u8, bridge]);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

pub fn decode(buf: &[u8]) -> Option<(Header, &[u8])> {
    if buf.len() < HEADER_LEN || buf[0..4] != MAGIC || buf[4] != VERSION {
        return None;
    }
    let game = Game::from_u8(buf[5])?;
    let page = Page::from_u8(buf[6])?;
    let seq = u32::from_le_bytes(buf[8..12].try_into().ok()?);
    let len = u32::from_le_bytes(buf[12..16].try_into().ok()?);
    let body = buf.get(HEADER_LEN..HEADER_LEN + len as usize)?;
    Some((Header { game, page, seq, len, bridge: buf[7] }, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut out = Vec::new();
        encode(Game::Evo, Page::Graphics, 42, &[1, 2, 3], &mut out);
        let (h, body) = decode(&out).unwrap();
        assert_eq!(h, Header { game: Game::Evo, page: Page::Graphics, seq: 42, len: 3, bridge: BRIDGE_VERSION });
        assert_eq!(body, &[1, 2, 3]);
    }

    #[test]
    fn old_bridge_packets_still_decode_as_version_0() {
        // A pre-version bridge wrote 0 in the then-reserved byte.
        let mut out = Vec::new();
        encode_as(0, Game::Ac, Page::Physics, 7, &[5; 4], &mut out);
        assert_eq!(out[7], 0);
        let (h, body) = decode(&out).unwrap();
        assert_eq!(h.bridge, 0);
        assert_eq!(body, &[5; 4]);
    }

    #[test]
    fn evo_has_its_own_section_names() {
        assert_eq!(Page::Graphics.mapping_name(Game::Evo), "Local\\acevo_pmf_graphics");
        assert_eq!(Page::Graphics.mapping_name(Game::Acc), "Local\\acpmf_graphics");
        assert_eq!(Page::Cars.mapping_name(Game::Ac), "Local\\laptrace_cars");
    }

    #[test]
    fn rally_uses_the_acpmf_names_and_its_own_game_byte() {
        // acr.exe creates Local\acpmf_physics|graphics|static (docs/ac-rally.md).
        assert_eq!(Page::Physics.mapping_name(Game::Rally), "Local\\acpmf_physics");
        assert_eq!(Page::Static.mapping_name(Game::Rally), "Local\\acpmf_static");
        assert_eq!(Game::parse("rally"), Some(Game::Rally));
        assert_eq!(Game::from_u8(Game::Rally as u8), Some(Game::Rally));
        assert_eq!(Game::Rally.name(), "rally");
    }

    #[test]
    fn rejects_truncated_and_foreign() {
        let mut out = Vec::new();
        encode(Game::Ac, Page::Physics, 1, &[9; 10], &mut out);
        assert!(decode(&out[..out.len() - 1]).is_none());
        assert!(decode(b"NOPE............").is_none());
    }
}
